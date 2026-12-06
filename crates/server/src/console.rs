//! Console output for the GUI-subsystem binary.
//!
//! The server is linked as a Windows GUI application so the Run key and the
//! tray never flash a console window. Such a process has no usable standard
//! handles, and `std` captures them before `main` runs, so `println!` would go
//! nowhere even after attaching to a terminal. [`init`] therefore attaches to
//! the launching console and keeps the handles it writes to; everything the
//! CLI prints goes through [`print`]/[`eprint`] (and [`Writer`] for `tracing`).

/// Writes CLI output; a no-op when there is no console (tray start).
pub fn print(text: &str) {
    stream(false).write_text(text);
}

/// Writes CLI errors.
pub fn eprint(text: &str) {
    stream(true).write_text(text);
}

/// [`print`] with a trailing newline.
pub fn println(text: &str) {
    print(&format!("{text}\n"));
}

/// [`eprint`] with a trailing newline.
pub fn eprintln(text: &str) {
    eprint(&format!("{text}\n"));
}

/// Handle-backed writer used by [`print`] and the `tracing` layer.
#[derive(Clone, Copy)]
pub struct Stream(imp::Stream);

impl std::io::Write for Stream {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        self.0.write(buffer)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

impl Stream {
    fn write_text(&mut self, text: &str) {
        self.0.write_text(text);
    }
}

fn stream(err: bool) -> Stream {
    let console = imp::state();
    Stream(if err { console.err } else { console.out })
}

/// Whether output goes to a real console, which allows ANSI colours.
pub fn is_console() -> bool {
    imp::state().out.console
}

/// Attaches to the launching terminal and remembers where to write.
///
/// Returns whether the process can write to a console, which decides if the
/// console log layer is installed.
pub fn init() -> bool {
    imp::init()
}

/// `MakeWriter` for the `tracing` console layer.
#[derive(Clone, Copy, Default)]
pub struct Writer {
    pub err: bool,
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Writer {
    type Writer = Stream;

    fn make_writer(&'a self) -> Self::Writer {
        stream(self.err)
    }
}

#[cfg(windows)]
mod imp {
    use std::io::{self, Write};
    use std::sync::OnceLock;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{GetFileType, WriteFile, FILE_TYPE_CHAR};
    use windows::Win32::System::Console::{
        AttachConsole, GetConsoleWindow, GetStdHandle, WriteConsoleW, ATTACH_PARENT_PROCESS,
        STD_ERROR_HANDLE, STD_HANDLE, STD_OUTPUT_HANDLE,
    };

    pub(super) struct Console {
        pub out: Stream,
        pub err: Stream,
    }

    /// A standard- or console-handle writer.
    ///
    /// The handle is kept as `usize` so the process-wide state stays `Sync`:
    /// raw handles are pointers and not `Send`/`Sync`.
    #[derive(Clone, Copy)]
    pub(super) struct Stream {
        handle: Option<usize>,
        /// True for a character device: text has to be written as UTF-16.
        pub console: bool,
    }

    impl Stream {
        fn new(handle: Option<HANDLE>) -> Self {
            let console = handle
                .map(|handle| unsafe { GetFileType(handle) } == FILE_TYPE_CHAR)
                .unwrap_or(false);
            Self {
                handle: handle.map(|handle| handle.0 as usize),
                console,
            }
        }

        /// Writes a whole string, converting to UTF-16 for a console so Cyrillic
        /// names and QR blocks survive the code page.
        pub(super) fn write_text(&mut self, text: &str) {
            let _ = self.write_all(text.as_bytes());
        }
    }

    impl Write for Stream {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            let Some(raw) = self.handle else {
                // No console: discard, exactly like writing to a closed handle.
                return Ok(buffer.len());
            };
            let handle = HANDLE(raw as _);
            if self.console {
                let wide: Vec<u16> = String::from_utf8_lossy(buffer).encode_utf16().collect();
                unsafe { WriteConsoleW(handle, &wide, None, None) }
                    .map_err(|err| io::Error::other(err.to_string()))?;
            } else {
                let mut written = 0u32;
                unsafe { WriteFile(handle, Some(buffer), Some(&mut written), None) }
                    .map_err(|err| io::Error::other(err.to_string()))?;
                return Ok(written as usize);
            }
            Ok(buffer.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    static STATE: OnceLock<Console> = OnceLock::new();

    pub(super) fn state() -> &'static Console {
        STATE.get_or_init(create)
    }

    pub(super) fn init() -> bool {
        let state = state();
        state.out.handle.is_some() || state.err.handle.is_some()
    }

    fn create() -> Console {
        // A terminal that started us may already pass usable handles (including
        // a redirected file or pipe); those must win over the console buffer.
        let mut out = inherited(STD_OUTPUT_HANDLE);
        let mut err = inherited(STD_ERROR_HANDLE);

        // Started from Explorer or the Run key: there is no parent console and
        // no window may appear.
        let attached = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_ok()
            || !unsafe { GetConsoleWindow() }.0.is_null();

        if attached {
            let buffer = console_buffer();
            out = out.or(buffer);
            err = err.or(buffer);
        }

        Console {
            out: Stream::new(out),
            err: Stream::new(err),
        }
    }

    /// A valid inherited handle, if the launcher provided one.
    fn inherited(std: STD_HANDLE) -> Option<HANDLE> {
        let handle = unsafe { GetStdHandle(std) }.ok()?;
        (!handle.is_invalid()).then_some(handle)
    }

    /// Screen buffer of the console attached with `AttachConsole`.
    fn console_buffer() -> Option<HANDLE> {
        use std::os::windows::io::AsRawHandle;

        let console = std::fs::OpenOptions::new()
            .write(true)
            .open("CONOUT$")
            .ok()?;
        let handle = HANDLE(console.as_raw_handle() as _);
        // The handle must outlive every write; leaking one file is cheap for a
        // process-lifetime resource.
        std::mem::forget(console);
        Some(handle)
    }
}

#[cfg(not(windows))]
mod imp {
    use std::io::{self, Write};

    pub(super) struct Console {
        pub out: Stream,
        pub err: Stream,
    }

    #[derive(Clone, Copy, Default)]
    pub(super) struct Stream {
        err: bool,
        pub console: bool,
    }

    impl Stream {
        pub(super) fn write_text(&mut self, text: &str) {
            let _ = self.write_all(text.as_bytes());
        }
    }

    impl Write for Stream {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            if self.err {
                io::stderr().write(buffer)
            } else {
                io::stdout().write(buffer)
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            if self.err {
                io::stderr().flush()
            } else {
                io::stdout().flush()
            }
        }
    }

    static STATE: Console = Console {
        out: Stream {
            err: false,
            console: true,
        },
        err: Stream {
            err: true,
            console: true,
        },
    };

    pub(super) fn state() -> &'static Console {
        &STATE
    }

    pub(super) fn init() -> bool {
        true
    }
}
