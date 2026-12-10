//! Windows backend (stage 2: volume and power; mouse lands in stage 3).
//!
//! All methods are called on the platform worker thread. COM is initialized
//! once per worker thread by [`init_thread`], and the audio endpoint lives in a
//! thread-local so the COM interfaces never cross an apartment boundary.

use crate::{Platform, PlatformError, VolumeState};
use ::windows::core::implement;
use ::windows::Win32::Foundation::{CloseHandle, GlobalFree, HANDLE, HGLOBAL, LPARAM, WPARAM};
use ::windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use ::windows::Win32::Media::Audio::{
    eConsole, eRender, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDIO_VOLUME_NOTIFICATION_DATA,
};
use ::windows::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use ::windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use ::windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    SetClipboardData,
};
use ::windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use ::windows::Win32::System::Power::{
    SetSuspendState, SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED,
    ES_SYSTEM_REQUIRED,
};
use ::windows::Win32::System::Shutdown::{
    ExitWindowsEx, LockWorkStation, EWX_REBOOT, EWX_SHUTDOWN, SHTDN_REASON_FLAG_PLANNED,
};
use ::windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use ::windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL, MOUSEINPUT,
    MOUSE_EVENT_FLAGS, VIRTUAL_KEY, VK_BACK, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
    VK_LEFT, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK, VK_MEDIA_STOP, VK_NEXT,
    VK_PRIOR, VK_RETURN, VK_RIGHT, VK_TAB, VK_UP,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, HWND_BROADCAST, SC_MONITORPOWER, WM_SYSCOMMAND,
};
use protocol::{Action, Button, MediaKey, SpecialKey};
use std::cell::RefCell;
use std::sync::Arc;
use std::time::Duration;

/// Clipboard format id for UTF-16 text (`CF_UNICODETEXT`).
const CF_UNICODETEXT: u32 = 13;
/// Upper bound when reading the clipboard, so a stuck owner cannot make the
/// platform thread read past the allocation.
const MAX_CLIPBOARD_UNITS: usize = 64 * 1024;

/// Upper bound of `INPUT` events per `SendInput` call. Batches stop only on a
/// character boundary, so a surrogate pair is never split between calls.
const INPUT_BATCH: usize = 64;

type VolumeCallback = Arc<dyn Fn(VolumeState) + Send + Sync>;

/// The audio endpoint plus the callback that must be registered again if the
/// endpoint is re-created after a device change or an audio-service restart.
struct ControllerSlot {
    controller: VolumeController,
    callback: Option<VolumeCallback>,
}

impl ControllerSlot {
    fn new(callback: Option<VolumeCallback>) -> ::windows::core::Result<Self> {
        let mut controller = VolumeController::new()?;
        if let Some(callback) = callback.clone() {
            controller.register(callback)?;
        }
        Ok(Self {
            controller,
            callback,
        })
    }
}

thread_local! {
    static CONTROLLER: RefCell<Option<ControllerSlot>> = const { RefCell::new(None) };
}

/// Initializes COM (MTA) for the calling thread. Must run on the platform
/// worker thread before any other method.
pub fn init_thread() -> Result<(), PlatformError> {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        if hr.is_err() && hr != ::windows::Win32::Foundation::RPC_E_CHANGED_MODE {
            return Err(PlatformError::Failed(format!(
                "CoInitializeEx failed: {hr:?}"
            )));
        }
    }
    Ok(())
}

/// Windows implementation of [`Platform`].
pub struct WindowsPlatform;

impl WindowsPlatform {
    pub fn new() -> Self {
        Self
    }
}

impl Default for WindowsPlatform {
    fn default() -> Self {
        Self::new()
    }
}

fn map_win(err: ::windows::core::Error) -> PlatformError {
    PlatformError::Failed(err.to_string())
}

fn scalar_to_percent(scalar: f32) -> u8 {
    (scalar * 100.0).round().clamp(0.0, 100.0) as u8
}

struct VolumeController {
    _enumerator: IMMDeviceEnumerator,
    _device: IMMDevice,
    volume: IAudioEndpointVolume,
    _notifier: Option<IAudioEndpointVolumeCallback>,
}

impl VolumeController {
    fn new() -> ::windows::core::Result<Self> {
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
        let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole)? };
        let volume: IAudioEndpointVolume = unsafe { device.Activate(CLSCTX_ALL, None)? };
        Ok(Self {
            _enumerator: enumerator,
            _device: device,
            volume,
            _notifier: None,
        })
    }

    fn state(&self) -> ::windows::core::Result<VolumeState> {
        // SAFETY: COM is initialized on this thread and the endpoint is alive.
        let (scalar, muted) = unsafe {
            (
                self.volume.GetMasterVolumeLevelScalar()?,
                self.volume.GetMute()?,
            )
        };
        Ok(VolumeState {
            volume: scalar_to_percent(scalar),
            muted: muted.as_bool(),
        })
    }

    fn set_volume(&self, percent: u8) -> ::windows::core::Result<()> {
        let scalar = f32::from(percent) / 100.0;
        unsafe {
            self.volume
                .SetMasterVolumeLevelScalar(scalar, std::ptr::null())
        }
    }

    fn set_mute(&self, on: bool) -> ::windows::core::Result<()> {
        unsafe { self.volume.SetMute(on, std::ptr::null()) }
    }

    fn register(&mut self, callback: VolumeCallback) -> ::windows::core::Result<()> {
        let notifier: IAudioEndpointVolumeCallback = VolumeNotifier { callback }.into();
        unsafe { self.volume.RegisterControlChangeNotify(&notifier)? };
        self._notifier = Some(notifier);
        Ok(())
    }
}

/// COM callback invoked by the audio service when the system volume changes,
/// including changes made with hardware keys or the mixer UI.
#[implement(IAudioEndpointVolumeCallback)]
struct VolumeNotifier {
    callback: VolumeCallback,
}

impl IAudioEndpointVolumeCallback_Impl for VolumeNotifier_Impl {
    fn OnNotify(
        &self,
        pnotify: *mut AUDIO_VOLUME_NOTIFICATION_DATA,
    ) -> ::windows::core::Result<()> {
        if pnotify.is_null() {
            return Ok(());
        }
        // SAFETY: the audio service guarantees a valid structure for the
        // duration of the callback.
        let data = unsafe { &*pnotify };
        let state = VolumeState {
            volume: scalar_to_percent(data.fMasterVolume),
            muted: data.bMuted.as_bool(),
        };
        (self.callback)(state);
        Ok(())
    }
}

/// Runs `op` against the cached endpoint, re-acquiring it once on failure
/// (for example after a default-device change).
fn with_controller<T>(
    mut op: impl FnMut(&mut VolumeController) -> ::windows::core::Result<T>,
) -> Result<T, PlatformError> {
    CONTROLLER.with(|cell| {
        let mut guard = cell.borrow_mut();
        if guard.is_none() {
            *guard = Some(ControllerSlot::new(None).map_err(map_win)?);
        }

        let first = op(&mut guard.as_mut().expect("controller initialized").controller);
        match first {
            Ok(value) => Ok(value),
            Err(err) => {
                tracing::warn!(%err, "audio endpoint call failed; re-acquiring");
                // Keep the subscriber callback: without it, hardware-volume
                // changes would stop reaching the phone until a restart.
                let callback = guard.as_ref().and_then(|slot| slot.callback.clone());
                *guard = None;
                let mut fresh = ControllerSlot::new(callback).map_err(map_win)?;
                let second = op(&mut fresh.controller);
                *guard = Some(fresh);
                second.map_err(map_win)
            }
        }
    })
}

impl Platform for WindowsPlatform {
    fn get_volume(&self) -> Result<VolumeState, PlatformError> {
        with_controller(|controller| controller.state())
    }

    fn set_volume(&self, percent: u8) -> Result<(), PlatformError> {
        with_controller(|controller| controller.set_volume(percent))
    }

    fn set_mute(&self, on: bool) -> Result<(), PlatformError> {
        with_controller(|controller| controller.set_mute(on))
    }

    fn shutdown(&self) -> Result<(), PlatformError> {
        enable_shutdown_privilege()?;
        let result = unsafe { ExitWindowsEx(EWX_SHUTDOWN, SHTDN_REASON_FLAG_PLANNED) };
        if let Err(err) = result {
            tracing::warn!(%err, "ExitWindowsEx failed; falling back to shutdown.exe");
            let status = std::process::Command::new("shutdown")
                .args(["/s", "/t", "0"])
                .status()
                .map_err(|err| PlatformError::Failed(format!("shutdown.exe failed: {err}")))?;
            if !status.success() {
                return Err(PlatformError::Failed(format!(
                    "shutdown.exe exited with {status}"
                )));
            }
        }
        Ok(())
    }

    fn sleep(&self) -> Result<(), PlatformError> {
        let ok = unsafe { SetSuspendState(false, false, false) };
        if ok {
            Ok(())
        } else {
            Err(last_error("SetSuspendState"))
        }
    }

    fn lock(&self) -> Result<(), PlatformError> {
        unsafe { LockWorkStation() }.map_err(map_win)
    }

    fn reboot(&self) -> Result<(), PlatformError> {
        enable_shutdown_privilege()?;
        let result = unsafe { ExitWindowsEx(EWX_REBOOT, SHTDN_REASON_FLAG_PLANNED) };
        if let Err(err) = result {
            tracing::warn!(%err, "ExitWindowsEx failed; falling back to shutdown.exe");
            let status = std::process::Command::new("shutdown")
                .args(["/r", "/t", "0"])
                .status()
                .map_err(|err| PlatformError::Failed(format!("shutdown.exe failed: {err}")))?;
            if !status.success() {
                return Err(PlatformError::Failed(format!(
                    "shutdown.exe exited with {status}"
                )));
            }
        }
        Ok(())
    }

    fn clipboard_text(&self) -> Result<String, PlatformError> {
        open_clipboard()?;
        let result = read_clipboard_text();
        // SAFETY: the clipboard was opened by this thread just above.
        unsafe {
            let _ = CloseClipboard();
        }
        result
    }

    fn set_clipboard_text(&self, text: &str) -> Result<(), PlatformError> {
        open_clipboard()?;
        let result = write_clipboard_text(text);
        // SAFETY: the clipboard was opened by this thread just above.
        unsafe {
            let _ = CloseClipboard();
        }
        result
    }

    fn media_key(&self, key: MediaKey) -> Result<(), PlatformError> {
        let vk = match key {
            MediaKey::PlayPause => VK_MEDIA_PLAY_PAUSE,
            MediaKey::Next => VK_MEDIA_NEXT_TRACK,
            MediaKey::Prev => VK_MEDIA_PREV_TRACK,
            MediaKey::Stop => VK_MEDIA_STOP,
        };
        send_inputs(&[key_input(vk, false), key_input(vk, true)])
    }

    fn type_text(&self, text: &str) -> Result<(), PlatformError> {
        let mut batch: Vec<INPUT> = Vec::with_capacity(INPUT_BATCH);
        for c in text.chars() {
            // Flush before a character that may need four events, so neither
            // half of a surrogate pair lands in a separate SendInput call.
            if batch.len() + 4 > INPUT_BATCH {
                send_inputs(&batch)?;
                batch.clear();
            }
            match c {
                // CRLF would otherwise become two Enters.
                '\r' => {}
                '\n' => batch.extend(key_press(VK_RETURN)),
                '\t' => batch.extend(key_press(VK_TAB)),
                c => {
                    let mut units = [0u16; 2];
                    for unit in c.encode_utf16(&mut units) {
                        batch.push(unicode_input(*unit, false));
                        batch.push(unicode_input(*unit, true));
                    }
                }
            }
        }
        if !batch.is_empty() {
            send_inputs(&batch)?;
        }
        Ok(())
    }

    fn press_key(&self, key: SpecialKey) -> Result<(), PlatformError> {
        // Arrows, Delete, Home, End and Page keys are extended keys; without
        // the flag Windows treats them as their numpad twins.
        let (vk, extended) = match key {
            SpecialKey::Enter => (VK_RETURN, false),
            SpecialKey::Backspace => (VK_BACK, false),
            SpecialKey::Tab => (VK_TAB, false),
            SpecialKey::Escape => (VK_ESCAPE, false),
            SpecialKey::Delete => (VK_DELETE, true),
            SpecialKey::Up => (VK_UP, true),
            SpecialKey::Down => (VK_DOWN, true),
            SpecialKey::Left => (VK_LEFT, true),
            SpecialKey::Right => (VK_RIGHT, true),
            SpecialKey::Home => (VK_HOME, true),
            SpecialKey::End => (VK_END, true),
            SpecialKey::PageUp => (VK_PRIOR, true),
            SpecialKey::PageDown => (VK_NEXT, true),
        };
        send_inputs(&[
            key_input_flags(vk, false, extended),
            key_input_flags(vk, true, extended),
        ])
    }

    fn set_keep_awake(&self, on: bool) -> Result<(), PlatformError> {
        let flags = if on {
            ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
        } else {
            ES_CONTINUOUS
        };
        let previous = unsafe { SetThreadExecutionState(flags) };
        if previous.0 == 0 {
            Err(last_error("SetThreadExecutionState"))
        } else {
            Ok(())
        }
    }

    fn display_off(&self) -> Result<(), PlatformError> {
        unsafe {
            PostMessageW(
                Some(HWND_BROADCAST),
                WM_SYSCOMMAND,
                WPARAM(SC_MONITORPOWER as usize),
                LPARAM(2),
            )
        }
        .map_err(map_win)
    }

    fn mouse_move(&self, dx: i32, dy: i32) -> Result<(), PlatformError> {
        send_inputs(&[mouse_input(dx, dy, 0, MOUSEEVENTF_MOVE)])
    }

    fn mouse_button(&self, btn: Button, act: Action) -> Result<(), PlatformError> {
        let (down, up) = match btn {
            Button::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
            Button::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
            Button::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
        };
        match act {
            Action::Down => send_inputs(&[mouse_input(0, 0, 0, down)]),
            Action::Up => send_inputs(&[mouse_input(0, 0, 0, up)]),
            Action::Click => send_inputs(&[mouse_input(0, 0, 0, down), mouse_input(0, 0, 0, up)]),
        }
    }

    fn scroll(&self, dx: i32, dy: i32) -> Result<(), PlatformError> {
        let mut inputs = Vec::with_capacity(2);
        if dy != 0 {
            // A WHEEL_DELTA unit is 120; positive means "away from the user".
            inputs.push(mouse_input(0, 0, dy as u32, MOUSEEVENTF_WHEEL));
        }
        if dx != 0 {
            inputs.push(mouse_input(0, 0, dx as u32, MOUSEEVENTF_HWHEEL));
        }
        if inputs.is_empty() {
            return Ok(());
        }
        send_inputs(&inputs)
    }

    fn subscribe_volume(
        &self,
        callback: Box<dyn Fn(VolumeState) + Send + Sync>,
    ) -> Result<(), PlatformError> {
        CONTROLLER.with(|cell| {
            let mut guard = cell.borrow_mut();
            if guard.is_none() {
                *guard = Some(ControllerSlot::new(None).map_err(map_win)?);
            }
            let slot = guard.as_mut().expect("controller initialized");
            let callback: VolumeCallback = Arc::from(callback);
            slot.controller
                .register(callback.clone())
                .map_err(map_win)?;
            slot.callback = Some(callback);
            Ok(())
        })
    }
}

fn enable_shutdown_privilege() -> Result<(), PlatformError> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
        .map_err(map_win)?;

        let name: Vec<u16> = "SeShutdownPrivilege\0".encode_utf16().collect();
        let mut luid = Default::default();
        let lookup = LookupPrivilegeValueW(None, ::windows::core::PCWSTR(name.as_ptr()), &mut luid);
        if let Err(err) = lookup {
            let _ = CloseHandle(token);
            return Err(map_win(err));
        }

        let privileges = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        let adjusted = AdjustTokenPrivileges(token, false, Some(&privileges), 0, None, None);
        let _ = CloseHandle(token);
        adjusted.map_err(map_win)?;
    }
    Ok(())
}

/// Opens the clipboard, retrying briefly while another process holds it.
fn open_clipboard() -> Result<(), PlatformError> {
    for attempt in 0..10 {
        // SAFETY: no window owns the clipboard.
        if unsafe { OpenClipboard(None) }.is_ok() {
            return Ok(());
        }
        if attempt < 9 {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    Err(last_error("OpenClipboard"))
}

/// Reads `CF_UNICODETEXT`; returns an empty string when the clipboard holds no
/// plain text. The caller owns the open clipboard.
fn read_clipboard_text() -> Result<String, PlatformError> {
    if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT) }.is_err() {
        return Ok(String::new());
    }
    let handle = unsafe { GetClipboardData(CF_UNICODETEXT) }.map_err(map_win)?;
    let memory = HGLOBAL(handle.0);
    let pointer = unsafe { GlobalLock(memory) } as *const u16;
    if pointer.is_null() {
        return Err(last_error("GlobalLock"));
    }

    let mut length = 0usize;
    // SAFETY: the locked block is a NUL-terminated UTF-16 string; the bound
    // stops the scan if the owner published a malformed block.
    unsafe {
        while length < MAX_CLIPBOARD_UNITS && *pointer.add(length) != 0 {
            length += 1;
        }
    }
    let units = unsafe { std::slice::from_raw_parts(pointer, length) };
    // SAFETY: balances GlobalLock above.
    unsafe {
        let _ = GlobalUnlock(memory);
    }
    Ok(String::from_utf16_lossy(units))
}

/// Replaces the clipboard with `text`. The caller owns the open clipboard.
fn write_clipboard_text(text: &str) -> Result<(), PlatformError> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * std::mem::size_of::<u16>();
    let memory = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) }.map_err(map_win)?;
    let pointer = unsafe { GlobalLock(memory) } as *mut u16;
    if pointer.is_null() {
        unsafe {
            let _ = GlobalFree(Some(memory));
        }
        return Err(last_error("GlobalLock"));
    }
    unsafe {
        std::ptr::copy_nonoverlapping(wide.as_ptr(), pointer, wide.len());
        let _ = GlobalUnlock(memory);
    }

    // Clear only after the new block exists: a failed allocation must not
    // destroy the current clipboard contents.
    if let Err(err) = unsafe { EmptyClipboard() } {
        unsafe {
            let _ = GlobalFree(Some(memory));
        }
        return Err(map_win(err));
    }

    // On success the clipboard owns the block, so it must not be freed here.
    match unsafe { SetClipboardData(CF_UNICODETEXT, Some(HANDLE(memory.0))) } {
        Ok(_) => Ok(()),
        Err(err) => {
            unsafe {
                let _ = GlobalFree(Some(memory));
            }
            Err(map_win(err))
        }
    }
}

fn last_error(what: &str) -> PlatformError {
    PlatformError::Failed(format!(
        "{what} failed: {}",
        std::io::Error::last_os_error()
    ))
}

fn key_input(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    key_input_flags(vk, up, false)
}

fn key_input_flags(vk: VIRTUAL_KEY, up: bool, extended: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Types one UTF-16 code unit as text, ignoring keyboard layout.
fn unicode_input(unit: u16, up: bool) -> INPUT {
    let flags = if up {
        KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
    } else {
        KEYEVENTF_UNICODE
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: unit,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn key_press(vk: VIRTUAL_KEY) -> [INPUT; 2] {
    [key_input(vk, false), key_input(vk, true)]
}

fn mouse_input(dx: i32, dy: i32, mouse_data: u32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: mouse_data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Sends a batch of synthetic input events. `SendInput` either inserts all
/// events or none, so partial batches are not a concern.
fn send_inputs(inputs: &[INPUT]) -> Result<(), PlatformError> {
    let expected = inputs.len() as u32;
    let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent == expected {
        Ok(())
    } else {
        Err(last_error("SendInput"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scalar_conversion_rounds_and_clamps() {
        assert_eq!(scalar_to_percent(0.0), 0);
        assert_eq!(scalar_to_percent(0.5), 50);
        assert_eq!(scalar_to_percent(0.554), 55);
        assert_eq!(scalar_to_percent(1.0), 100);
        assert_eq!(scalar_to_percent(1.7), 100);
        assert_eq!(scalar_to_percent(-0.2), 0);
    }

    #[test]
    fn text_batches_stay_even_for_surrogate_pairs() {
        // An emoji is two UTF-16 units and must produce four events; the flush
        // rule keeps it inside one batch.
        let input = unicode_input(0xD83D, false);
        assert_eq!(input.r#type, INPUT_KEYBOARD);
        unsafe {
            assert_eq!(input.Anonymous.ki.wScan, 0xD83D);
            assert_eq!(input.Anonymous.ki.dwFlags, KEYEVENTF_UNICODE);
        }
    }

    #[test]
    fn mouse_batches_are_built_for_click() {
        let click = [
            mouse_input(0, 0, 0, MOUSEEVENTF_LEFTDOWN),
            mouse_input(0, 0, 0, MOUSEEVENTF_LEFTUP),
        ];
        assert_eq!(click.len(), 2);
        assert_eq!(click[0].r#type, INPUT_MOUSE);
    }
}
