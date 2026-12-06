//! Shared server state: platform handle, config, cached volume and the
//! volume-change broadcast channel.

use crate::auth::Authenticator;
use crate::config::Config;
use crate::devices::DeviceStore;
use crate::pairing::PairingManager;
use platform::{PlatformError, PlatformHandle, VolumeState};
use std::sync::{Arc, RwLock};
use tokio::sync::broadcast;

pub struct ServerState {
    pub platform: PlatformHandle,
    pub config: Config,
    pub auth: Authenticator,
    pub pairing: PairingManager,
    volume: RwLock<VolumeState>,
    volume_tx: broadcast::Sender<VolumeState>,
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
}
