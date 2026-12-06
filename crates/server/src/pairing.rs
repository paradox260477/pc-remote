//! Pairing window, one-time codes, QR payload and terminal/PNG rendering.

use crate::auth::constant_time_eq;
use anyhow::{Context, Result};
use protocol::PAIRING_WINDOW;
use qrcode::{Color, QrCode};
use rand::RngCore;
use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Wrong codes allowed before the window is closed.
const MAX_ATTEMPTS: u32 = 5;

/// Width of the white border around the QR modules, in modules.
pub const QR_QUIET_ZONE: u32 = 4;

struct Window {
    code: String,
    expires: Instant,
    attempts: u32,
}

/// Holds at most one active pairing window.
pub struct PairingManager {
    window: Mutex<Option<Window>>,
}

/// Snapshot of an open window, used by the tray/CLI to render the QR.
pub struct PairingStatus {
    pub code: String,
    pub remaining: Duration,
}

impl Default for PairingManager {
    fn default() -> Self {
        Self::new()
    }
}

impl PairingManager {
    pub fn new() -> Self {
        Self {
            window: Mutex::new(None),
        }
    }

    /// Opens a fresh 120-second window and returns its one-time code.
    pub fn open(&self) -> String {
        let code = generate_code();
        *self.window.lock().expect("pairing lock poisoned") = Some(Window {
            code: code.clone(),
            expires: Instant::now() + PAIRING_WINDOW,
            attempts: 0,
        });
        code
    }

    /// Closes the window, if any. Called after a successful pairing, on tray
    /// request and on failed-attempt limits.
    pub fn close(&self) {
        *self.window.lock().expect("pairing lock poisoned") = None;
    }

    /// Returns the open window without consuming it (for display only).
    pub fn status(&self) -> Option<PairingStatus> {
        let mut guard = self.window.lock().expect("pairing lock poisoned");
        let window = guard.as_ref()?;
        if Instant::now() >= window.expires {
            *guard = None;
            return None;
        }
        Some(PairingStatus {
            code: window.code.clone(),
            remaining: window.expires.saturating_duration_since(Instant::now()),
        })
    }

    /// Validates and consumes a pairing code. A wrong code counts as an
    /// attempt; too many failures close the window.
    pub fn redeem(&self, code: &str) -> bool {
        let mut guard = self.window.lock().expect("pairing lock poisoned");
        let Some(window) = guard.as_mut() else {
            return false;
        };
        if Instant::now() >= window.expires {
            *guard = None;
            return false;
        }
        if constant_time_eq(window.code.as_bytes(), code.as_bytes()) {
            *guard = None;
            return true;
        }
        window.attempts += 1;
        if window.attempts >= MAX_ATTEMPTS {
            *guard = None;
        }
        false
    }

    /// Whether a window is currently open.
    pub fn is_open(&self) -> bool {
        self.status().is_some()
    }
}

/// Six decimal digits; enough for a 120-second window with a five-attempt cap.
fn generate_code() -> String {
    let mut bytes = [0u8; 8];
    rand::rng().fill_bytes(&mut bytes);
    let value = u64::from_le_bytes(bytes) % 1_000_000;
    format!("{value:06}")
}

/// `pcremote://pair?host=…&port=…&fp=…&code=…` scanned by the Android client.
pub fn pairing_uri(host: &str, port: u16, fingerprint: &str, code: &str) -> String {
    format!("pcremote://pair?host={host}&port={port}&fp={fingerprint}&code={code}")
}

/// Picks a LAN IPv4 address, preferring private ranges over link-local and
/// virtual adapters. This is only used for the QR URI; TLS still binds all
/// interfaces.
pub fn local_ipv4() -> Option<Ipv4Addr> {
    let interfaces = if_addrs::get_if_addrs().ok()?;
    interfaces
        .into_iter()
        .filter(|iface| !iface.is_loopback())
        .filter_map(|iface| match iface.ip() {
            std::net::IpAddr::V4(ip) => Some(ip),
            std::net::IpAddr::V6(_) => None,
        })
        .filter(|ip| !ip.is_link_local())
        .min_by_key(|ip| match ip.octets() {
            [192, 168, _, _] => 0,
            [10, _, _, _] => 1,
            [172, second, _, _] if (16..=31).contains(&second) => 2,
            _ => 3,
        })
}

/// Renders the URI as block characters for the console.
pub fn render_unicode(uri: &str) -> Result<String> {
    let code = QrCode::new(uri.as_bytes()).context("failed to build QR code")?;
    Ok(code
        .render::<qrcode::render::unicode::Dense1x2>()
        .quiet_zone(true)
        .build())
}

/// Writes a 24-bit BMP with a four-module quiet zone.
///
/// A BMP needs no image codec and opens in every browser, which makes the QR
/// easy to display next to the server during pairing.
pub fn write_bmp(uri: &str, path: &Path, scale: u32) -> Result<()> {
    let image = bmp_image(uri, scale)?;
    std::fs::write(path, &image.bytes)
        .with_context(|| format!("failed to write {}", path.display()))
}

/// A rendered QR code: the bytes of a 24-bit BMP plus its pixel side.
///
/// BMP needs no image codec, so both the tray window and the console path can
/// display the code without pulling in an image library.
pub struct QrImage {
    pub bytes: Vec<u8>,
    pub side: u32,
}

/// Number of QR modules (without the quiet zone) needed for `uri`.
pub fn qr_modules(uri: &str) -> Result<u32> {
    Ok(QrCode::new(uri.as_bytes())
        .context("failed to build QR code")?
        .width() as u32)
}

/// Pixel side of a QR rendered at `scale` pixels per module.
pub fn qr_side(modules: u32, scale: u32) -> u32 {
    (modules + QR_QUIET_ZONE * 2) * scale.max(1)
}

/// Renders `uri` as a 24-bit BMP in memory.
pub fn bmp_image(uri: &str, scale: u32) -> Result<QrImage> {
    const QUIET: u32 = QR_QUIET_ZONE;
    let scale = scale.max(1);
    let code = QrCode::new(uri.as_bytes()).context("failed to build QR code")?;
    let modules = code.width() as u32;
    let colors = code.to_colors();

    let side = qr_side(modules, scale);
    let row_bytes = (side * 3).div_ceil(4) * 4;
    let image_size = row_bytes * side;
    let file_size = 54 + image_size;

    let mut out: Vec<u8> = Vec::with_capacity(file_size as usize);

    // BITMAPFILEHEADER
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());

    // BITMAPINFOHEADER
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(side as i32).to_le_bytes());
    out.extend_from_slice(&(side as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&image_size.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    // BMP rows are stored bottom-up; light modules are white, dark are black.
    let padding = row_bytes - side * 3;
    for y in (0..side).rev() {
        for x in 0..side {
            let module_x = x / scale;
            let module_y = y / scale;
            let dark = module_x >= QUIET
                && module_y >= QUIET
                && module_x < QUIET + modules
                && module_y < QUIET + modules
                && colors[((module_y - QUIET) * modules + (module_x - QUIET)) as usize]
                    == Color::Dark;
            let pixel = if dark { [0u8, 0, 0] } else { [255u8, 255, 255] };
            out.extend_from_slice(&pixel);
        }
        out.resize(out.len() + padding as usize, 0);
    }

    Ok(QrImage { bytes: out, side })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_code_is_six_digits() {
        let manager = PairingManager::new();
        let code = manager.open();
        assert_eq!(code.len(), 6);
        assert!(code.chars().all(|c| c.is_ascii_digit()));
        assert!(manager.is_open());
    }

    #[test]
    fn code_is_one_time_and_window_closes() {
        let manager = PairingManager::new();
        let code = manager.open();
        assert!(manager.redeem(&code));
        assert!(!manager.redeem(&code));
        assert!(!manager.is_open());
    }

    #[test]
    fn wrong_codes_close_the_window_after_five_attempts() {
        let manager = PairingManager::new();
        let code = manager.open();
        for _ in 0..4 {
            assert!(!manager.redeem("000000"));
            assert!(manager.is_open());
        }
        assert!(!manager.redeem("000000"));
        assert!(!manager.is_open());
        assert!(!manager.redeem(&code));
    }

    #[test]
    fn close_invalidates_the_window() {
        let manager = PairingManager::new();
        let code = manager.open();
        manager.close();
        assert!(!manager.redeem(&code));
    }

    #[test]
    fn uri_contains_all_pairing_fields() {
        let uri = pairing_uri("192.168.1.10", 47800, &"a".repeat(64), "123456");
        assert_eq!(
            uri,
            format!(
                "pcremote://pair?host=192.168.1.10&port=47800&fp={}&code=123456",
                "a".repeat(64)
            )
        );
    }

    #[test]
    fn bmp_writer_produces_a_valid_header() {
        let path = std::env::temp_dir().join(format!("pc-remote-qr-{}.bmp", std::process::id()));
        write_bmp(
            "pcremote://pair?host=127.0.0.1&port=47800&fp=x&code=1",
            &path,
            4,
        )
        .unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[0..2], b"BM");
        assert!(bytes.len() > 54);
        let declared = u32::from_le_bytes([bytes[2], bytes[3], bytes[4], bytes[5]]);
        assert_eq!(declared as usize, bytes.len());
        let _ = std::fs::remove_file(path);
    }
}
