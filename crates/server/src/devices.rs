//! Persistent device registry and token authentication.
//!
//! Only SHA-256 hashes of device tokens are written to `devices.json`; the
//! plaintext token exists solely in the `paired` reply and in the phone's
//! storage. Tokens, codes and hashes must never be logged.

use crate::auth::constant_time_eq;
use anyhow::{Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// A paired device. The plaintext token is never persisted.
#[derive(Clone, Serialize, Deserialize)]
struct DeviceRecord {
    device_id: String,
    name: String,
    token_hash: String,
    paired_at: u64,
}

/// Thread-safe registry backed by a JSON file.
pub struct DeviceStore {
    path: PathBuf,
    records: Mutex<Vec<DeviceRecord>>,
}

impl DeviceStore {
    /// Loads the registry, treating a missing file as empty.
    pub fn load(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        let records = if path.exists() {
            let data = fs::read_to_string(&path)
                .with_context(|| format!("failed to read {}", path.display()))?;
            serde_json::from_str(&data)
                .with_context(|| format!("invalid device registry {}", path.display()))?
        } else {
            Vec::new()
        };
        Ok(Self {
            path,
            records: Mutex::new(records),
        })
    }

    /// Verifies a token for the given device in constant time.
    pub fn verify(&self, device_id: &str, token: &str) -> bool {
        let candidate = hash_token(token);
        let records = self.records.lock().expect("device store lock poisoned");
        records.iter().any(|record| {
            record.device_id == device_id
                && constant_time_eq(record.token_hash.as_bytes(), candidate.as_bytes())
        })
    }

    /// Whether the device id is known to this server.
    pub fn contains(&self, device_id: &str) -> bool {
        self.records
            .lock()
            .expect("device store lock poisoned")
            .iter()
            .any(|record| record.device_id == device_id)
    }

    /// Number of paired devices.
    pub fn len(&self) -> usize {
        self.records
            .lock()
            .expect("device store lock poisoned")
            .len()
    }

    /// Whether no device has been paired yet.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Stores (or refreshes) a device and returns its new plaintext token.
    ///
    /// The caller must only put the token into the `paired` frame; it must not
    /// be logged or persisted anywhere else.
    pub fn upsert(&self, device_id: &str, name: &str) -> Result<String> {
        let token = generate_token();
        let hash = hash_token(&token);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or_default();

        let mut records = self.records.lock().expect("device store lock poisoned");
        if let Some(record) = records.iter_mut().find(|r| r.device_id == device_id) {
            record.name = name.to_owned();
            record.token_hash = hash;
            record.paired_at = now;
        } else {
            records.push(DeviceRecord {
                device_id: device_id.to_owned(),
                name: name.to_owned(),
                token_hash: hash,
                paired_at: now,
            });
        }
        self.save(&records)?;
        Ok(token)
    }

    fn save(&self, records: &[DeviceRecord]) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        let json = serde_json::to_string_pretty(records)?;
        // A rename would be atomic, but Windows refuses to replace existing
        // files; devices.json is small enough that a direct write is fine.
        fs::write(&self.path, json)
            .with_context(|| format!("failed to write {}", self.path.display()))?;
        Ok(())
    }
}

/// Hashes a device token for storage/comparison.
pub fn hash_token(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

/// Generates a 256-bit token, URL-safe without padding.
pub fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Ensures the parent directory exists for tests and callers that build paths.
pub fn ensure_parent(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store() -> (DeviceStore, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "pc-remote-devices-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = dir.join("devices.json");
        (DeviceStore::load(&path).unwrap(), path)
    }

    #[test]
    fn token_round_trip_and_reload() {
        let (store, path) = temp_store();
        let token = store.upsert("device-1", "Pixel").unwrap();

        assert!(store.verify("device-1", &token));
        assert!(!store.verify("device-1", "wrong"));
        assert!(!store.verify("device-2", &token));

        let reloaded = DeviceStore::load(&path).unwrap();
        assert!(reloaded.verify("device-1", &token));
        assert_eq!(reloaded.len(), 1);
    }

    #[test]
    fn re_pairing_replaces_the_old_token() {
        let (store, _) = temp_store();
        let first = store.upsert("device-1", "Pixel").unwrap();
        let second = store.upsert("device-1", "Pixel 9").unwrap();

        assert!(!store.verify("device-1", &first));
        assert!(store.verify("device-1", &second));
        assert_eq!(store.len(), 1);
    }

    #[test]
    fn registry_never_contains_the_plaintext_token() {
        let (store, path) = temp_store();
        let token = store.upsert("device-1", "Pixel").unwrap();

        let json = fs::read_to_string(path).unwrap();
        assert!(!json.contains(&token));
        assert!(json.contains(&hash_token(&token)));
    }

    #[test]
    fn generated_tokens_are_unique_and_long() {
        let a = generate_token();
        let b = generate_token();
        assert_ne!(a, b);
        assert_eq!(a.len(), 43);
    }
}
