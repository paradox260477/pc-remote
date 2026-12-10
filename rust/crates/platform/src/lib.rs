//! Platform abstraction. The core server talks to this trait only, so Linux
//! and macOS backends can be added later without touching session logic.
//!
//! Windows implementation lands in stage 2/3; until then [`create_platform`]
//! returns the mock.

pub mod handle;
pub mod mock;
#[cfg(windows)]
pub mod windows;

pub use handle::PlatformHandle;
use protocol::{Action, Button, MediaKey, SpecialKey};
use std::sync::Arc;

/// Current audio state of the default render endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VolumeState {
    pub volume: u8,
    pub muted: bool,
}

/// Failure returned by a platform operation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlatformError {
    #[error("not supported: {0}")]
    NotSupported(String),
    #[error("platform failure: {0}")]
    Failed(String),
}

/// All blocking syscalls live behind this trait. Implementations must be
/// cheap to call from a dedicated thread and safe to share.
pub trait Platform: Send + Sync {
    fn get_volume(&self) -> Result<VolumeState, PlatformError>;
    fn set_volume(&self, percent: u8) -> Result<(), PlatformError>;
    fn set_mute(&self, on: bool) -> Result<(), PlatformError>;
    fn shutdown(&self) -> Result<(), PlatformError>;
    fn sleep(&self) -> Result<(), PlatformError>;
    fn display_off(&self) -> Result<(), PlatformError>;
    /// Locks the current session without logging out.
    fn lock(&self) -> Result<(), PlatformError>;
    /// Restarts the machine.
    fn reboot(&self) -> Result<(), PlatformError>;
    /// Plain text from the system clipboard; empty when it holds none.
    fn clipboard_text(&self) -> Result<String, PlatformError>;
    /// Replaces the system clipboard with plain text.
    fn set_clipboard_text(&self, text: &str) -> Result<(), PlatformError>;
    /// Presses one of the media transport keys.
    fn media_key(&self, key: MediaKey) -> Result<(), PlatformError>;
    /// Types text into the window that has the keyboard focus.
    fn type_text(&self, text: &str) -> Result<(), PlatformError>;
    /// Presses one non-text key in the focused window.
    fn press_key(&self, key: SpecialKey) -> Result<(), PlatformError>;
    /// While `on`, keeps the system and the display awake.
    fn set_keep_awake(&self, on: bool) -> Result<(), PlatformError>;
    fn mouse_move(&self, dx: i32, dy: i32) -> Result<(), PlatformError>;
    fn mouse_button(&self, btn: Button, act: Action) -> Result<(), PlatformError>;
    fn scroll(&self, dx: i32, dy: i32) -> Result<(), PlatformError>;
    /// Registers a callback invoked when the system volume changes (including
    /// via hardware keys). Implementations may support a single subscriber.
    fn subscribe_volume(
        &self,
        cb: Box<dyn Fn(VolumeState) + Send + Sync>,
    ) -> Result<(), PlatformError>;
}

/// Creates the platform backend for the current OS.
pub fn create_platform() -> Arc<dyn Platform> {
    #[cfg(windows)]
    {
        Arc::new(windows::WindowsPlatform::new())
    }
    #[cfg(not(windows))]
    {
        Arc::new(mock::MockPlatform::new())
    }
}
