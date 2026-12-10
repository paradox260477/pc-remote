//! In-memory platform used by tests, the console mode and non-Windows builds.
//! It records every call so session-level tests can assert on effects.

use crate::{Platform, PlatformError, VolumeState};
use protocol::{Action, Button, MediaKey, SpecialKey};
use std::sync::{Arc, Mutex};

/// One recorded platform call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MockCall {
    SetVolume(u8),
    SetMute(bool),
    Shutdown,
    Sleep,
    DisplayOff,
    Lock,
    Reboot,
    GetClipboard,
    SetClipboard(String),
    MediaKey(MediaKey),
    TypeText(String),
    PressKey(SpecialKey),
    KeepAwake(bool),
    MouseMove(i32, i32),
    MouseButton(Button, Action),
    Scroll(i32, i32),
}

type VolumeCallback = Arc<dyn Fn(VolumeState) + Send + Sync>;

/// Deterministic [`Platform`] implementation.
#[derive(Default)]
pub struct MockPlatform {
    state: Mutex<VolumeState>,
    calls: Mutex<Vec<MockCall>>,
    subscribers: Mutex<Vec<VolumeCallback>>,
    clipboard: Mutex<String>,
}

impl MockPlatform {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns and clears the recorded calls.
    pub fn take_calls(&self) -> Vec<MockCall> {
        std::mem::take(&mut *self.calls.lock().expect("mock mutex poisoned"))
    }

    /// Returns the recorded calls without clearing them.
    pub fn calls(&self) -> Vec<MockCall> {
        self.calls.lock().expect("mock mutex poisoned").clone()
    }

    pub fn volume_state(&self) -> VolumeState {
        *self.state.lock().expect("mock mutex poisoned")
    }

    /// Simulates a volume change made outside the server (hardware keys,
    /// mixer UI) and notifies subscribers.
    pub fn simulate_external_volume(&self, state: VolumeState) {
        *self.state.lock().expect("mock mutex poisoned") = state;
        self.notify(state);
    }

    fn notify(&self, state: VolumeState) {
        let subscribers: Vec<VolumeCallback> = {
            let guard = self.subscribers.lock().expect("mock mutex poisoned");
            guard.clone()
        };
        for cb in subscribers {
            cb(state);
        }
    }

    fn record(&self, call: MockCall) {
        self.calls.lock().expect("mock mutex poisoned").push(call);
    }
}

impl Platform for MockPlatform {
    fn get_volume(&self) -> Result<VolumeState, PlatformError> {
        Ok(self.volume_state())
    }

    fn set_volume(&self, percent: u8) -> Result<(), PlatformError> {
        self.record(MockCall::SetVolume(percent));
        let mut state = self.state.lock().expect("mock mutex poisoned");
        state.volume = percent.min(100);
        let snapshot = *state;
        drop(state);
        self.notify(snapshot);
        Ok(())
    }

    fn set_mute(&self, on: bool) -> Result<(), PlatformError> {
        self.record(MockCall::SetMute(on));
        let mut state = self.state.lock().expect("mock mutex poisoned");
        state.muted = on;
        let snapshot = *state;
        drop(state);
        self.notify(snapshot);
        Ok(())
    }

    fn shutdown(&self) -> Result<(), PlatformError> {
        self.record(MockCall::Shutdown);
        Ok(())
    }

    fn sleep(&self) -> Result<(), PlatformError> {
        self.record(MockCall::Sleep);
        Ok(())
    }

    fn display_off(&self) -> Result<(), PlatformError> {
        self.record(MockCall::DisplayOff);
        Ok(())
    }

    fn lock(&self) -> Result<(), PlatformError> {
        self.record(MockCall::Lock);
        Ok(())
    }

    fn reboot(&self) -> Result<(), PlatformError> {
        self.record(MockCall::Reboot);
        Ok(())
    }

    fn clipboard_text(&self) -> Result<String, PlatformError> {
        self.record(MockCall::GetClipboard);
        Ok(self.clipboard.lock().expect("mock mutex poisoned").clone())
    }

    fn set_clipboard_text(&self, text: &str) -> Result<(), PlatformError> {
        self.record(MockCall::SetClipboard(text.to_owned()));
        *self.clipboard.lock().expect("mock mutex poisoned") = text.to_owned();
        Ok(())
    }

    fn media_key(&self, key: MediaKey) -> Result<(), PlatformError> {
        self.record(MockCall::MediaKey(key));
        Ok(())
    }

    fn set_keep_awake(&self, on: bool) -> Result<(), PlatformError> {
        self.record(MockCall::KeepAwake(on));
        Ok(())
    }

    fn type_text(&self, text: &str) -> Result<(), PlatformError> {
        self.record(MockCall::TypeText(text.to_owned()));
        Ok(())
    }

    fn press_key(&self, key: SpecialKey) -> Result<(), PlatformError> {
        self.record(MockCall::PressKey(key));
        Ok(())
    }

    fn mouse_move(&self, dx: i32, dy: i32) -> Result<(), PlatformError> {
        self.record(MockCall::MouseMove(dx, dy));
        Ok(())
    }

    fn mouse_button(&self, btn: Button, act: Action) -> Result<(), PlatformError> {
        self.record(MockCall::MouseButton(btn, act));
        Ok(())
    }

    fn scroll(&self, dx: i32, dy: i32) -> Result<(), PlatformError> {
        self.record(MockCall::Scroll(dx, dy));
        Ok(())
    }

    fn subscribe_volume(
        &self,
        cb: Box<dyn Fn(VolumeState) + Send + Sync>,
    ) -> Result<(), PlatformError> {
        self.subscribers
            .lock()
            .expect("mock mutex poisoned")
            .push(Arc::from(cb));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU8, Ordering};

    #[test]
    fn records_calls_and_updates_state() {
        let mock = MockPlatform::new();
        mock.set_volume(42).unwrap();
        mock.set_mute(true).unwrap();
        mock.mouse_move(10, -5).unwrap();
        mock.mouse_button(Button::Left, Action::Click).unwrap();
        mock.scroll(0, 120).unwrap();
        mock.display_off().unwrap();
        mock.lock().unwrap();
        mock.reboot().unwrap();
        mock.set_clipboard_text("clip").unwrap();
        assert_eq!(mock.clipboard_text().unwrap(), "clip");
        mock.media_key(MediaKey::Next).unwrap();
        mock.type_text("hi").unwrap();
        mock.press_key(SpecialKey::Enter).unwrap();
        mock.set_keep_awake(true).unwrap();

        assert_eq!(
            mock.volume_state(),
            VolumeState {
                volume: 42,
                muted: true
            }
        );
        assert_eq!(
            mock.take_calls(),
            vec![
                MockCall::SetVolume(42),
                MockCall::SetMute(true),
                MockCall::MouseMove(10, -5),
                MockCall::MouseButton(Button::Left, Action::Click),
                MockCall::Scroll(0, 120),
                MockCall::DisplayOff,
                MockCall::Lock,
                MockCall::Reboot,
                MockCall::SetClipboard("clip".into()),
                MockCall::GetClipboard,
                MockCall::MediaKey(MediaKey::Next),
                MockCall::TypeText("hi".into()),
                MockCall::PressKey(SpecialKey::Enter),
                MockCall::KeepAwake(true),
            ]
        );
        assert!(mock.take_calls().is_empty());
    }

    #[test]
    fn notifies_subscribers() {
        let mock = MockPlatform::new();
        let seen = Arc::new(AtomicU8::new(0));
        let seen_clone = Arc::clone(&seen);
        mock.subscribe_volume(Box::new(move |state| {
            seen_clone.store(state.volume, Ordering::SeqCst);
        }))
        .unwrap();

        mock.set_volume(77).unwrap();
        assert_eq!(seen.load(Ordering::SeqCst), 77);

        mock.simulate_external_volume(VolumeState {
            volume: 33,
            muted: true,
        });
        assert_eq!(seen.load(Ordering::SeqCst), 33);
    }
}
