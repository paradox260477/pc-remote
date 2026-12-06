//! Authentication primitives.

use crate::devices::DeviceStore;
use std::sync::Arc;

/// Compares two byte strings in constant time (length leakage is acceptable:
/// token lengths are public).
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Verifies `hello` tokens against the persistent device registry.
#[derive(Clone)]
pub struct Authenticator {
    devices: Arc<DeviceStore>,
}

impl Authenticator {
    pub fn new(devices: Arc<DeviceStore>) -> Self {
        Self { devices }
    }

    pub fn verify(&self, device_id: &str, candidate: &str) -> bool {
        self.devices.verify(device_id, candidate)
    }

    /// Registers a device after a valid pairing code and returns its token.
    pub fn pair_device(&self, device_id: &str, name: &str) -> anyhow::Result<String> {
        self.devices.upsert(device_id, name)
    }

    pub fn is_paired(&self, device_id: &str) -> bool {
        self.devices.contains(device_id)
    }

    /// Number of devices paired with this server.
    pub fn device_count(&self) -> usize {
        self.devices.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_eq_semantics() {
        assert!(constant_time_eq(b"", b""));
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
    }
}
