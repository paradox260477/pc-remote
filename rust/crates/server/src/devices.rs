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
use std::io::Write as _;
use std::path::PathBuf;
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

/// Public view of a paired device; the token hash stays private.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    pub device_id: String,
    pub name: String,
    pub paired_at: u64,
}

/// Thread-safe registry backed by a JSON file.
pub struct DeviceStore {
    path: PathBuf,
    records: Mutex<Vec<DeviceRecord>>,
}

impl DeviceStore {
    /// Loads the registry, treating a missing file as empty.
    ///
    /// An unreadable file (power loss mid-write, hand editing) is moved aside
    /// and the server starts with no paired devices: refusing to start would
    /// leave nothing to fix from the tray.
    pub fn load(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        let records = match fs::read_to_string(&path) {
            Ok(data) => match serde_json::from_str(&data) {
                Ok(records) => records,
                Err(err) => {
                    let backup = path.with_extension("json.bad");
                    let moved = fs::rename(&path, &backup).is_ok();
                    tracing::warn!(
                        %err,
                        path = %path.display(),
                        backup = moved.then(|| backup.display().to_string()),
                        "device registry is unreadable; starting with no paired devices"
                    );
                    Vec::new()
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(err) => {
                return Err(err).with_context(|| format!("failed to read {}", path.display()))
            }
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

    /// Snapshot of paired devices, without token hashes.
    pub fn list(&self) -> Vec<DeviceInfo> {
        self.records
            .lock()
            .expect("device store lock poisoned")
            .iter()
            .map(|record| DeviceInfo {
                device_id: record.device_id.clone(),
                name: record.name.clone(),
                paired_at: record.paired_at,
            })
            .collect()
    }

    /// Removes one device. Returns whether it was present.
    pub fn remove(&self, device_id: &str) -> Result<bool> {
        let mut records = self.records.lock().expect("device store lock poisoned");
        let before = records.len();
        records.retain(|record| record.device_id != device_id);
        let removed = records.len() != before;
        if removed {
            self.save(&records)?;
        }
        Ok(removed)
    }

    /// Removes every paired device, revoking all tokens.
    pub fn remove_all(&self) -> Result<()> {
        let mut records = self.records.lock().expect("device store lock poisoned");
        records.clear();
        self.save(&records)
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
        // Write to a sibling file and rename over the registry: a crash in the
        // middle of the write would otherwise leave a truncated JSON that used
        // to keep the server from starting. `fs::rename` replaces an existing
        // file on Windows (MoveFileExW with MOVEFILE_REPLACE_EXISTING) and on
        // Unix, so the swap is atomic.
        // Unique per write: two servers pointed at one data directory (tests do
        // that in parallel) must not fight over a single temporary name.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let temp = self
            .path
            .with_extension(format!("json.{}.{seq}.tmp", std::process::id()));
        {
            let mut file = fs::File::create(&temp)
                .with_context(|| format!("failed to create {}", temp.display()))?;
            file.write_all(json.as_bytes())
                .with_context(|| format!("failed to write {}", temp.display()))?;
            file.sync_all()
                .with_context(|| format!("failed to flush {}", temp.display()))?;
        }
        fs::rename(&temp, &self.path).with_context(|| {
            format!(
                "failed to replace {} with {}",
                self.path.display(),
                temp.display()
            )
        })?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store() -> (DeviceStore, PathBuf) {
        // Always unique: several tests run in parallel and SystemTime alone can
        // repeat on Windows' coarse clock, making them share one registry file.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("pc-remote-devices-{}-{seq}", std::process::id()));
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
    fn a_device_can_be_removed_and_stays_removed_after_reload() {
        let (store, path) = temp_store();
        store.upsert("device-1", "Pixel").unwrap();
        let token = store.upsert("device-2", "Tablet").unwrap();

        assert!(store.remove("device-1").unwrap());
        assert!(!store.remove("device-1").unwrap());
        assert_eq!(store.len(), 1);
        assert!(store.verify("device-2", &token));

        let reloaded = DeviceStore::load(&path).unwrap();
        assert_eq!(reloaded.len(), 1);
        assert_eq!(reloaded.list()[0].device_id, "device-2");
    }

    #[test]
    fn remove_all_revokes_every_token() {
        let (store, path) = temp_store();
        let token = store.upsert("device-1", "Pixel").unwrap();
        store.upsert("device-2", "Tablet").unwrap();

        store.remove_all().unwrap();
        assert!(store.is_empty());
        assert!(!store.verify("device-1", &token));
        assert!(DeviceStore::load(&path).unwrap().is_empty());
    }

    #[test]
    fn list_contains_names_but_never_hashes() {
        let (store, _) = temp_store();
        store.upsert("device-1", "Pixel 9").unwrap();
        let listed = store.list();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].device_id, "device-1");
        assert_eq!(listed[0].name, "Pixel 9");
    }

    #[test]
    fn generated_tokens_are_unique_and_long() {
        let a = generate_token();
        let b = generate_token();
        assert_ne!(a, b);
        assert_eq!(a.len(), 43);
    }

    #[test]
    fn a_broken_registry_is_moved_aside_and_still_loads() {
        let dir = std::env::temp_dir().join(format!(
            "pc-remote-devices-bad-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("devices.json");
        // A truncated write, as after a power loss.
        fs::write(&path, "[{\"device_id\":\"pixel\",\"token_hash\"").unwrap();

        let store = DeviceStore::load(&path).expect("a broken registry must not block startup");
        assert_eq!(store.len(), 0);
        assert!(!path.exists(), "the broken file is moved aside");
        assert!(dir.join("devices.json.bad").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn saving_leaves_a_valid_file_and_no_temporary() {
        let (store, path) = temp_store();
        store.upsert("device-1", "Pixel").unwrap();
        store.upsert("device-1", "Pixel 9").unwrap();

        let leftovers: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temporary files left: {leftovers:?}");
        let reloaded = DeviceStore::load(&path).unwrap();
        assert_eq!(reloaded.len(), 1);
        assert!(fs::read_to_string(&path).unwrap().starts_with('['));
    }
}
