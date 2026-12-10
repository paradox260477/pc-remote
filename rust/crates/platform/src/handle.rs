//! Async facade over a [`Platform`] implementation.
//!
//! All blocking and COM-bound calls run on one dedicated thread. Async code
//! sends requests over a `std::sync::mpsc` channel and awaits a `oneshot`
//! response, so the tokio runtime never blocks.

use crate::{Platform, PlatformError, VolumeState};
use protocol::{Action, Button, MediaKey, SpecialKey};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;
use tokio::sync::oneshot;

type PlatformResult<T> = Result<T, PlatformError>;

enum Request {
    GetVolume(oneshot::Sender<PlatformResult<VolumeState>>),
    SetVolume(u8, oneshot::Sender<PlatformResult<()>>),
    SetMute(bool, oneshot::Sender<PlatformResult<()>>),
    Shutdown(oneshot::Sender<PlatformResult<()>>),
    Sleep(oneshot::Sender<PlatformResult<()>>),
    DisplayOff(oneshot::Sender<PlatformResult<()>>),
    Lock(oneshot::Sender<PlatformResult<()>>),
    Reboot(oneshot::Sender<PlatformResult<()>>),
    GetClipboard(oneshot::Sender<PlatformResult<String>>),
    SetClipboard(String, oneshot::Sender<PlatformResult<()>>),
    MediaKey(MediaKey, oneshot::Sender<PlatformResult<()>>),
    TypeText(String, oneshot::Sender<PlatformResult<()>>),
    PressKey(SpecialKey, oneshot::Sender<PlatformResult<()>>),
    KeepAwake(bool, oneshot::Sender<PlatformResult<()>>),
    MouseMove(i32, i32, oneshot::Sender<PlatformResult<()>>),
    MouseButton(Button, Action, oneshot::Sender<PlatformResult<()>>),
    Scroll(i32, i32, oneshot::Sender<PlatformResult<()>>),
    SubscribeVolume(Box<dyn Fn(VolumeState) + Send + Sync>),
}

/// Cheaply cloneable handle to the platform worker thread.
#[derive(Clone)]
pub struct PlatformHandle {
    tx: mpsc::Sender<Request>,
}

impl PlatformHandle {
    /// Starts the worker thread that owns `platform`.
    pub fn spawn(platform: Arc<dyn Platform>) -> Self {
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("pc-remote-platform".to_owned())
            .spawn(move || {
                #[cfg(windows)]
                if let Err(err) = crate::windows::init_thread() {
                    tracing::error!(%err, "failed to initialize COM on the platform thread");
                }
                worker(platform, rx);
            })
            .expect("failed to spawn platform thread");
        Self { tx }
    }

    pub async fn get_volume(&self) -> PlatformResult<VolumeState> {
        let (tx, rx) = oneshot::channel();
        self.send(Request::GetVolume(tx))?;
        rx.await.map_err(worker_gone)?
    }

    pub async fn set_volume(&self, percent: u8) -> PlatformResult<()> {
        let (tx, rx) = oneshot::channel();
        self.send(Request::SetVolume(percent, tx))?;
        rx.await.map_err(worker_gone)?
    }

    pub async fn set_mute(&self, on: bool) -> PlatformResult<()> {
        let (tx, rx) = oneshot::channel();
        self.send(Request::SetMute(on, tx))?;
        rx.await.map_err(worker_gone)?
    }

    pub async fn shutdown(&self) -> PlatformResult<()> {
        let (tx, rx) = oneshot::channel();
        self.send(Request::Shutdown(tx))?;
        rx.await.map_err(worker_gone)?
    }

    pub async fn sleep(&self) -> PlatformResult<()> {
        let (tx, rx) = oneshot::channel();
        self.send(Request::Sleep(tx))?;
        rx.await.map_err(worker_gone)?
    }

    pub async fn display_off(&self) -> PlatformResult<()> {
        let (tx, rx) = oneshot::channel();
        self.send(Request::DisplayOff(tx))?;
        rx.await.map_err(worker_gone)?
    }

    pub async fn lock(&self) -> PlatformResult<()> {
        let (tx, rx) = oneshot::channel();
        self.send(Request::Lock(tx))?;
        rx.await.map_err(worker_gone)?
    }

    pub async fn reboot(&self) -> PlatformResult<()> {
        let (tx, rx) = oneshot::channel();
        self.send(Request::Reboot(tx))?;
        rx.await.map_err(worker_gone)?
    }

    pub async fn clipboard_text(&self) -> PlatformResult<String> {
        let (tx, rx) = oneshot::channel();
        self.send(Request::GetClipboard(tx))?;
        rx.await.map_err(worker_gone)?
    }

    pub async fn set_clipboard_text(&self, text: String) -> PlatformResult<()> {
        let (tx, rx) = oneshot::channel();
        self.send(Request::SetClipboard(text, tx))?;
        rx.await.map_err(worker_gone)?
    }

    pub async fn media_key(&self, key: MediaKey) -> PlatformResult<()> {
        let (tx, rx) = oneshot::channel();
        self.send(Request::MediaKey(key, tx))?;
        rx.await.map_err(worker_gone)?
    }

    pub async fn type_text(&self, text: String) -> PlatformResult<()> {
        let (tx, rx) = oneshot::channel();
        self.send(Request::TypeText(text, tx))?;
        rx.await.map_err(worker_gone)?
    }

    pub async fn press_key(&self, key: SpecialKey) -> PlatformResult<()> {
        let (tx, rx) = oneshot::channel();
        self.send(Request::PressKey(key, tx))?;
        rx.await.map_err(worker_gone)?
    }

    pub async fn set_keep_awake(&self, on: bool) -> PlatformResult<()> {
        let (tx, rx) = oneshot::channel();
        self.send(Request::KeepAwake(on, tx))?;
        rx.await.map_err(worker_gone)?
    }

    pub async fn mouse_move(&self, dx: i32, dy: i32) -> PlatformResult<()> {
        let (tx, rx) = oneshot::channel();
        self.send(Request::MouseMove(dx, dy, tx))?;
        rx.await.map_err(worker_gone)?
    }

    pub async fn mouse_button(&self, btn: Button, act: Action) -> PlatformResult<()> {
        let (tx, rx) = oneshot::channel();
        self.send(Request::MouseButton(btn, act, tx))?;
        rx.await.map_err(worker_gone)?
    }

    pub async fn scroll(&self, dx: i32, dy: i32) -> PlatformResult<()> {
        let (tx, rx) = oneshot::channel();
        self.send(Request::Scroll(dx, dy, tx))?;
        rx.await.map_err(worker_gone)?
    }

    /// Registers a callback for system volume changes. Fire-and-forget.
    pub fn subscribe_volume(
        &self,
        cb: Box<dyn Fn(VolumeState) + Send + Sync>,
    ) -> PlatformResult<()> {
        self.send(Request::SubscribeVolume(cb))
    }

    fn send(&self, req: Request) -> PlatformResult<()> {
        self.tx
            .send(req)
            .map_err(|_| PlatformError::Failed("platform worker stopped".to_owned()))
    }
}

fn worker_gone(_: oneshot::error::RecvError) -> PlatformError {
    PlatformError::Failed("platform worker stopped".to_owned())
}

fn worker(platform: Arc<dyn Platform>, rx: mpsc::Receiver<Request>) {
    while let Ok(req) = rx.recv() {
        match req {
            Request::GetVolume(tx) => {
                let _ = tx.send(platform.get_volume());
            }
            Request::SetVolume(v, tx) => {
                let _ = tx.send(platform.set_volume(v));
            }
            Request::SetMute(on, tx) => {
                let _ = tx.send(platform.set_mute(on));
            }
            Request::Shutdown(tx) => {
                let _ = tx.send(platform.shutdown());
            }
            Request::Sleep(tx) => {
                let _ = tx.send(platform.sleep());
            }
            Request::DisplayOff(tx) => {
                let _ = tx.send(platform.display_off());
            }
            Request::Lock(tx) => {
                let _ = tx.send(platform.lock());
            }
            Request::Reboot(tx) => {
                let _ = tx.send(platform.reboot());
            }
            Request::GetClipboard(tx) => {
                let _ = tx.send(platform.clipboard_text());
            }
            Request::SetClipboard(text, tx) => {
                let _ = tx.send(platform.set_clipboard_text(&text));
            }
            Request::MediaKey(key, tx) => {
                let _ = tx.send(platform.media_key(key));
            }
            Request::TypeText(text, tx) => {
                let _ = tx.send(platform.type_text(&text));
            }
            Request::PressKey(key, tx) => {
                let _ = tx.send(platform.press_key(key));
            }
            Request::KeepAwake(on, tx) => {
                let _ = tx.send(platform.set_keep_awake(on));
            }
            Request::MouseMove(dx, dy, tx) => {
                let _ = tx.send(platform.mouse_move(dx, dy));
            }
            Request::MouseButton(btn, act, tx) => {
                let _ = tx.send(platform.mouse_button(btn, act));
            }
            Request::Scroll(dx, dy, tx) => {
                let _ = tx.send(platform.scroll(dx, dy));
            }
            Request::SubscribeVolume(cb) => {
                if let Err(err) = platform.subscribe_volume(cb) {
                    tracing::warn!(%err, "volume subscription failed");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{MockCall, MockPlatform};

    fn handle(mock: Arc<MockPlatform>) -> PlatformHandle {
        PlatformHandle::spawn(mock)
    }

    #[tokio::test]
    async fn proxy_calls_run_on_worker() {
        let mock = Arc::new(MockPlatform::new());
        let handle = handle(Arc::clone(&mock));

        assert_eq!(handle.get_volume().await.unwrap(), VolumeState::default());
        handle.set_volume(30).await.unwrap();
        handle.set_mute(true).await.unwrap();
        handle.mouse_move(1, 2).await.unwrap();
        handle
            .mouse_button(Button::Left, Action::Click)
            .await
            .unwrap();
        handle.scroll(0, 120).await.unwrap();
        handle.display_off().await.unwrap();
        handle.type_text("hi".into()).await.unwrap();
        handle.press_key(SpecialKey::Enter).await.unwrap();

        assert_eq!(
            handle.get_volume().await.unwrap(),
            VolumeState {
                volume: 30,
                muted: true
            }
        );
        assert_eq!(
            mock.take_calls(),
            vec![
                MockCall::SetVolume(30),
                MockCall::SetMute(true),
                MockCall::MouseMove(1, 2),
                MockCall::MouseButton(Button::Left, Action::Click),
                MockCall::Scroll(0, 120),
                MockCall::DisplayOff,
                MockCall::TypeText("hi".into()),
                MockCall::PressKey(SpecialKey::Enter),
            ]
        );
    }
}
