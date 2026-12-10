//! Shared server state: platform handle, config, cached volume and the
//! volume-change broadcast channel.

use crate::auth::Authenticator;
use crate::config::Config;
use crate::devices::DeviceStore;
use crate::files::OutgoingFile;
use crate::pairing::PairingManager;
use platform::{PlatformError, PlatformHandle, VolumeState};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, RwLock};
use tokio::sync::{broadcast, watch};

/// A file the PC wants to send to the phone that is connected now.
#[derive(Debug, Clone)]
pub struct PushJob {
    /// Unique per push, so progress of one file never mixes with another
    /// file that has the same name and size.
    pub id: u64,
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
}

/// How far a file push to the phone has got; the tray draws a progress bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushProgress {
    pub id: u64,
    pub name: String,
    pub sent: u64,
    pub total: u64,
}

pub struct ServerState {
    pub platform: PlatformHandle,
    pub config: Config,
    pub auth: Authenticator,
    pub pairing: PairingManager,
    volume: RwLock<VolumeState>,
    volume_tx: broadcast::Sender<VolumeState>,
    /// Sessions currently asking the PC to stay awake. The platform flag is
    /// process-wide, so the last release turns it off for everyone.
    keep_awake: AtomicUsize,
    /// Authenticated sessions; a push needs at least one.
    sessions: AtomicUsize,
    /// Files the tray asked the server to send. Every session subscribes, so a
    /// file reaches every connected phone.
    push_tx: broadcast::Sender<Arc<PushJob>>,
    /// Latest progress of a push, shared by all sessions and read by the tray.
    push_progress: watch::Sender<Option<PushProgress>>,
    /// Last push id handed out; progress is keyed by it.
    push_seq: AtomicU64,
    /// Tray callback that announces a received file. `None` without a tray.
    /// Tray callback that announces a received file. `None` without a tray.
    file_alerts: RwLock<Option<mpsc::Sender<PathBuf>>>,
}

impl ServerState {
    pub fn new(platform: PlatformHandle, config: Config) -> anyhow::Result<Arc<Self>> {
        let (volume_tx, _) = broadcast::channel(64);
        let (push_tx, _) = broadcast::channel(8);
        let (push_progress, _) = watch::channel(None);

        // System volume changes (hardware keys, mixer UI) are pushed from the
        // platform worker into the broadcast channel.
        let tx = volume_tx.clone();
        if let Err(err) = platform.subscribe_volume(Box::new(move |state| {
            let _ = tx.send(state);
        })) {
            tracing::warn!(%err, "failed to subscribe to system volume changes");
        }

        let devices = Arc::new(DeviceStore::load(config.data_dir.join("devices.json"))?);
        let auth = Authenticator::new(devices);
        Ok(Arc::new(Self {
            platform,
            config,
            auth,
            pairing: PairingManager::new(),
            volume: RwLock::new(VolumeState::default()),
            volume_tx,
            keep_awake: AtomicUsize::new(0),
            sessions: AtomicUsize::new(0),
            push_tx,
            push_progress,
            push_seq: AtomicU64::new(0),
            file_alerts: RwLock::new(None),
        }))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<VolumeState> {
        self.volume_tx.subscribe()
    }

    pub fn cached_volume(&self) -> VolumeState {
        *self.volume.read().expect("volume lock poisoned")
    }

    pub fn set_cached_volume(&self, state: VolumeState) {
        *self.volume.write().expect("volume lock poisoned") = state;
    }

    /// Re-reads the volume from the platform and refreshes the cache.
    pub async fn refresh_volume(&self) -> Result<VolumeState, PlatformError> {
        let state = self.platform.get_volume().await?;
        self.set_cached_volume(state);
        Ok(state)
    }

    /// Counts a session that finished authentication.
    pub fn session_opened(&self) {
        self.sessions.fetch_add(1, Ordering::SeqCst);
    }

    /// Drops one session from the count.
    pub fn session_closed(&self) {
        let _ = self
            .sessions
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                Some(n.saturating_sub(1))
            });
    }

    /// Whether a phone is connected now.
    pub fn has_sessions(&self) -> bool {
        self.sessions.load(Ordering::SeqCst) > 0
    }

    /// Hands the file at `path` to every connected session. Fails when the file
    /// cannot be read, is too large for the protocol, or no phone is connected.
    pub fn queue_push(&self, path: PathBuf) -> anyhow::Result<PushJob> {
        anyhow::ensure!(self.has_sessions(), "нет подключённого телефона");
        let file = OutgoingFile::open(&path)
            .map_err(|err| anyhow::anyhow!("не удалось прочитать файл: {err}"))?;
        anyhow::ensure!(file.size() > 0, "файл пустой");
        anyhow::ensure!(
            file.size() <= protocol::MAX_FILE_SIZE,
            "файл больше {} МБ",
            protocol::MAX_FILE_SIZE / (1024 * 1024)
        );
        let job = PushJob {
            id: self.push_seq.fetch_add(1, Ordering::Relaxed) + 1,
            path,
            name: file.name().to_owned(),
            size: file.size(),
        };
        // No receiver means no session is listening; `has_sessions` covers it.
        let _ = self.push_tx.send(Arc::new(job.clone()));
        Ok(job)
    }

    /// Subscribes a session to the files the tray wants to send.
    pub fn subscribe_pushes(&self) -> broadcast::Receiver<Arc<PushJob>> {
        self.push_tx.subscribe()
    }

    /// Records how far a push has got. Several sessions may send the same file
    /// to different phones, so progress only moves forward for one push; a
    /// newer push always replaces the report.
    pub fn report_push_progress(&self, progress: PushProgress) {
        self.push_progress
            .send_if_modified(|current| match current {
                Some(prev) if prev.id == progress.id => {
                    if progress.sent <= prev.sent {
                        false
                    } else {
                        prev.sent = progress.sent;
                        true
                    }
                }
                _ => {
                    *current = Some(progress);
                    true
                }
            });
    }

    /// Subscribes the tray to push progress.
    pub fn subscribe_push_progress(&self) -> watch::Receiver<Option<PushProgress>> {
        self.push_progress.subscribe()
    }

    /// Sets the tray callback for received files.
    pub fn set_file_alerts(&self, alerts: mpsc::Sender<PathBuf>) {
        *self.file_alerts.write().expect("alerts lock poisoned") = Some(alerts);
    }

    /// Tells the tray that a file arrived; a no-op without a tray.
    pub fn notify_file_saved(&self, path: &Path) {
        if let Some(tx) = self
            .file_alerts
            .read()
            .expect("alerts lock poisoned")
            .as_ref()
        {
            let _ = tx.send(path.to_path_buf());
        }
    }

    /// Registers a keep-awake request; `true` when it is the first one.
    pub fn acquire_keep_awake(&self) -> bool {
        self.keep_awake.fetch_add(1, Ordering::SeqCst) == 0
    }

    /// Drops one keep-awake request; `true` when none are left.
    pub fn release_keep_awake(&self) -> bool {
        let mut current = self.keep_awake.load(Ordering::SeqCst);
        loop {
            if current == 0 {
                return false;
            }
            match self.keep_awake.compare_exchange(
                current,
                current - 1,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return current == 1,
                Err(actual) => current = actual,
            }
        }
    }
}
