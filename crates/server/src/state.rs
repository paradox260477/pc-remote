//! Shared server state: platform handle, config, cached volume and the
//! volume-change broadcast channel.

use crate::auth::Authenticator;
use crate::config::Config;
use crate::devices::DeviceStore;
use crate::pairing::PairingManager;
use platform::{PlatformError, PlatformHandle, VolumeState};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use tokio::sync::broadcast;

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
}

impl ServerState {
    pub fn new(platform: PlatformHandle, config: Config) -> anyhow::Result<Arc<Self>> {
        let (volume_tx, _) = broadcast::channel(64);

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
