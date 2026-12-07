//! One server per data directory.
//!
//! Sign-in autostart can start the server while a copy is already running by
//! hand. Instead of fighting for the port, the second process detects the first
//! through a named mutex, asks it (through a named event) to show its pairing
//! window and exits.

#[cfg(windows)]
mod imp {
    use anyhow::{Context, Result};
    use sha2::{Digest, Sha256};
    use std::path::Path;
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0,
    };
    use windows::Win32::System::Threading::{
        CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE,
        INFINITE,
    };

    /// Holds the instance mutex for as long as the value lives.
    pub struct Guard {
        _mutex: OwnedHandle,
        show: Option<ShowEvent>,
    }

    impl Guard {
        /// Moves the show-window event out, so the tray can wait on it.
        pub fn take_show(&mut self) -> Option<ShowEvent> {
            self.show.take()
        }
    }

    pub struct OwnedHandle(HANDLE);
    // The handle is only used from the thread that drops it.
    unsafe impl Send for OwnedHandle {}

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    /// Auto-reset event: one [`request_show`] call releases one [`ShowEvent::wait`].
    pub struct ShowEvent(OwnedHandle);

    // Waits are thread-safe; the event is shared with the tray thread.
    unsafe impl Send for ShowEvent {}
    unsafe impl Sync for ShowEvent {}

    impl ShowEvent {
        /// Blocks until another process asks for the window. `false` on error.
        pub fn wait(&self) -> bool {
            unsafe { WaitForSingleObject(self.0 .0, INFINITE) == WAIT_OBJECT_0 }
        }
    }

    /// Short stable suffix so unrelated data directories get unrelated names.
    fn suffix(data_dir: &Path) -> String {
        let canonical = std::fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
        let mut hasher = Sha256::new();
        hasher.update(canonical.to_string_lossy().to_lowercase().as_bytes());
        let digest = hasher.finalize();
        digest[..8]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn mutex_name(data_dir: &Path) -> String {
        format!("Local\\pc-remote-{}.mutex", suffix(data_dir))
    }

    fn show_name(data_dir: &Path) -> String {
        format!("Local\\pc-remote-{}.show", suffix(data_dir))
    }

    /// Takes the instance lock; `None` means another process already holds it.
    pub fn acquire(data_dir: &Path) -> Result<Option<Guard>> {
        let name = HSTRING::from(mutex_name(data_dir));
        let mutex = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }
            .context("failed to create the single-instance mutex")?;
        let mutex = OwnedHandle(mutex);
        // A successful call still reports the taken name through the last error.
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            return Ok(None);
        }

        let name = HSTRING::from(show_name(data_dir));
        let show = unsafe { CreateEventW(None, false, false, PCWSTR(name.as_ptr())) }
            .context("failed to create the show-window event")?;
        Ok(Some(Guard {
            _mutex: mutex,
            show: Some(ShowEvent(OwnedHandle(show))),
        }))
    }

    /// Asks the running instance to show its window; `false` if there is none.
    pub fn request_show(data_dir: &Path) -> bool {
        let name = HSTRING::from(show_name(data_dir));
        let Ok(event) = (unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(name.as_ptr())) })
        else {
            return false;
        };
        let signaled = unsafe { SetEvent(event) }.is_ok();
        unsafe {
            let _ = CloseHandle(event);
        }
        signaled
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn temp_dir(label: &str) -> std::path::PathBuf {
            let dir =
                std::env::temp_dir().join(format!("pc-remote-{label}-{}", std::process::id()));
            let _ = std::fs::create_dir_all(&dir);
            dir
        }

        #[test]
        fn second_acquire_is_refused_until_the_first_is_dropped() {
            let dir = temp_dir("instance");
            let first = acquire(&dir).unwrap().expect("first acquire");
            assert!(acquire(&dir).unwrap().is_none());
            drop(first);
            assert!(acquire(&dir).unwrap().is_some());
        }

        #[test]
        fn request_show_wakes_the_listener_once() {
            let dir = temp_dir("show");
            let mut guard = acquire(&dir).unwrap().expect("first acquire");
            let show = guard.take_show().expect("show event");
            assert!(request_show(&dir));
            assert!(show.wait());
        }

        #[test]
        fn different_directories_do_not_share_names() {
            assert_ne!(
                mutex_name(Path::new("C:\\one")),
                mutex_name(Path::new("C:\\two"))
            );
        }
    }
}

#[cfg(windows)]
pub use imp::{acquire, request_show, Guard, ShowEvent};

/// Other platforms have no per-session namespace to key on; nothing is refused.
#[cfg(not(windows))]
pub struct Guard;

#[cfg(not(windows))]
impl Guard {
    pub fn take_show(&mut self) -> Option<ShowEvent> {
        None
    }
}

#[cfg(not(windows))]
pub struct ShowEvent;

#[cfg(not(windows))]
impl ShowEvent {
    pub fn wait(&self) -> bool {
        false
    }
}

#[cfg(not(windows))]
pub fn acquire(_data_dir: &std::path::Path) -> anyhow::Result<Option<Guard>> {
    Ok(Some(Guard))
}

#[cfg(not(windows))]
pub fn request_show(_data_dir: &std::path::Path) -> bool {
    false
}
