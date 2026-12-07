//! Pairing window, one-time codes, QR payload and terminal/PNG rendering.

use crate::auth::constant_time_eq;
use anyhow::{Context, Result};
use protocol::PAIRING_WINDOW;
use qrcode::{Color, QrCode};
use rand::RngCore;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Wrong codes allowed before the window is closed.
const MAX_ATTEMPTS: u32 = 5;
/// Failures from one address before it is temporarily blocked.
const PER_IP_FREE_ATTEMPTS: u32 = 3;
/// First block for one address; it doubles with each further failure.
const IP_BLOCK_BASE: Duration = Duration::from_secs(2);
/// Upper bound for one address block.
const IP_BLOCK_MAX: Duration = Duration::from_secs(60);
/// Forget an address after this long without attempts.
const IP_FAILURE_TTL: Duration = Duration::from_secs(600);
/// Length of the one-time pairing code.
const CODE_LEN: usize = 8;
/// 32 unambiguous characters: 26 letters without I/O plus 8 digits.
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// Width of the white border around the QR modules, in modules.
pub const QR_QUIET_ZONE: u32 = 4;

struct Window {
    code: String,
    expires: Instant,
    attempts: u32,
}

/// Holds at most one active pairing window and per-address failure state.
pub struct PairingManager {
    window: Mutex<Option<Window>>,
    failures: Mutex<HashMap<IpAddr, IpFailures>>,
}

/// Outcome of redeeming a code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedeemOutcome {
    /// The code matched and the window is consumed.
    Accepted,
    /// The code was wrong, expired or no window is open.
    Rejected,
    /// This address tried too often and is temporarily blocked.
    RateLimited,
}

struct IpFailures {
    failures: u32,
    blocked_until: Instant,
    last_seen: Instant,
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
            failures: Mutex::new(HashMap::new()),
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
    /// attempt; too many failures close the window. One address is blocked
    /// for a growing delay after [`PER_IP_FREE_ATTEMPTS`] failures, so the
    /// six-digit-era brute force no longer works even while a window is open.
    pub fn redeem(&self, code: &str, peer: IpAddr) -> RedeemOutcome {
        let now = Instant::now();
        {
            let mut failures = self.failures.lock().expect("pairing lock poisoned");
            failures.retain(|_, state| now.duration_since(state.last_seen) < IP_FAILURE_TTL);
            if let Some(state) = failures.get_mut(&peer) {
                state.last_seen = now;
                if now < state.blocked_until {
                    return RedeemOutcome::RateLimited;
                }
            }
        }

        let mut guard = self.window.lock().expect("pairing lock poisoned");
        let Some(window) = guard.as_mut() else {
            return RedeemOutcome::Rejected;
        };
        if now >= window.expires {
            *guard = None;
            return RedeemOutcome::Rejected;
        }
        if constant_time_eq(window.code.as_bytes(), code.as_bytes()) {
            *guard = None;
            self.failures
                .lock()
                .expect("pairing lock poisoned")
                .remove(&peer);
            return RedeemOutcome::Accepted;
        }

        window.attempts += 1;
        if window.attempts >= MAX_ATTEMPTS {
            *guard = None;
        }
        drop(guard);

        let mut failures = self.failures.lock().expect("pairing lock poisoned");
        let state = failures.entry(peer).or_insert(IpFailures {
            failures: 0,
            blocked_until: now,
            last_seen: now,
        });
        state.failures += 1;
        state.last_seen = now;
        if state.failures >= PER_IP_FREE_ATTEMPTS {
            let extra = state.failures - PER_IP_FREE_ATTEMPTS;
            let factor = 1u32 << extra.min(5);
            state.blocked_until = now + (IP_BLOCK_BASE * factor).min(IP_BLOCK_MAX);
        }
        RedeemOutcome::Rejected
    }

    /// Whether a window is currently open.
    pub fn is_open(&self) -> bool {
        self.status().is_some()
    }
}

/// Eight characters from a 32-character alphabet: 40 bits, useless to guess
/// even if a window is left open for hours.
fn generate_code() -> String {
    let mut bytes = [0u8; CODE_LEN];
    rand::rng().fill_bytes(&mut bytes);
    bytes
        .iter()
        .map(|byte| CODE_ALPHABET[usize::from(*byte) % CODE_ALPHABET.len()] as char)
        .collect()
}

/// `pcremote://pair?host=…&port=…&fp=…&code=…` scanned by the Android client.
pub fn pairing_uri(host: &str, port: u16, fingerprint: &str, code: &str) -> String {
    let host = uri_host(host);
    format!("pcremote://pair?host={host}&port={port}&fp={fingerprint}&code={code}")
}

/// Picks a LAN IPv4 address. The address of the default route wins, which is
/// the one a phone on the same network can usually reach; the interface list
/// is the fallback when there is no default route (offline LAN). This is only
/// used for the QR URI; TLS still binds all interfaces.
pub fn local_ipv4() -> Option<Ipv4Addr> {
    if let Some(ip) = default_route_ipv4() {
        return Some(ip);
    }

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

/// Local address the OS would use for an outbound connection. A UDP
/// `connect` chooses the route without sending any packet.
fn default_route_ipv4() -> Option<Ipv4Addr> {
    let socket = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(8, 8, 8, 8), 80)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_link_local() => Some(ip),
        _ => None,
    }
}

/// Formats an address for the QR URI: brackets IPv6 literals and percent-encodes
/// characters that would otherwise split the query (`&`, `#`, `?`, `%`).
pub fn uri_host(host: &str) -> String {
    let host = host.trim();
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    let mut encoded = String::with_capacity(host.len());
    for byte in host.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(byte, b'.' | b'-' | b'_' | b'~' | b'[' | b']' | b':')
        {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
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

    fn loopback() -> IpAddr {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    }

    #[test]
    fn pairing_code_is_eight_unambiguous_characters() {
        let manager = PairingManager::new();
        let code = manager.open();
        assert_eq!(code.len(), CODE_LEN);
        assert!(code.chars().all(|c| CODE_ALPHABET.contains(&(c as u8))));
        assert!(manager.is_open());
    }

    #[test]
    fn code_is_one_time_and_window_closes() {
        let manager = PairingManager::new();
        let code = manager.open();
        assert_eq!(manager.redeem(&code, loopback()), RedeemOutcome::Accepted);
        assert_eq!(manager.redeem(&code, loopback()), RedeemOutcome::Rejected);
        assert!(!manager.is_open());
    }

    #[test]
    fn wrong_codes_close_the_window_after_five_attempts() {
        let manager = PairingManager::new();
        let code = manager.open();
        // Different addresses, so the per-address block does not stop the
        // global five-attempt counter.
        for octet in 1..=4 {
            let peer = IpAddr::V4(Ipv4Addr::new(127, 0, 0, octet));
            assert_eq!(manager.redeem("00000000", peer), RedeemOutcome::Rejected);
            assert!(manager.is_open());
        }
        assert_eq!(
            manager.redeem("00000000", IpAddr::V4(Ipv4Addr::new(127, 0, 0, 5))),
            RedeemOutcome::Rejected
        );
        assert!(!manager.is_open());
        assert_eq!(manager.redeem(&code, loopback()), RedeemOutcome::Rejected);
    }

    #[test]
    fn one_address_is_blocked_after_three_failures() {
        let manager = PairingManager::new();
        let code = manager.open();
        for _ in 0..PER_IP_FREE_ATTEMPTS {
            assert_eq!(
                manager.redeem("00000000", loopback()),
                RedeemOutcome::Rejected
            );
        }
        // Even the right code is refused while the address is blocked.
        assert_eq!(
            manager.redeem(&code, loopback()),
            RedeemOutcome::RateLimited
        );
        assert!(manager.is_open());
        // Another phone on another address can still pair.
        assert_eq!(
            manager.redeem(&code, IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)),
            RedeemOutcome::Accepted
        );
    }

    #[test]
    fn close_invalidates_the_window() {
        let manager = PairingManager::new();
        let code = manager.open();
        manager.close();
        assert_eq!(manager.redeem(&code, loopback()), RedeemOutcome::Rejected);
    }

    #[test]
    fn uri_contains_all_pairing_fields() {
        let uri = pairing_uri("192.168.1.10", 47800, &"a".repeat(64), "ABCD2345");
        assert_eq!(
            uri,
            format!(
                "pcremote://pair?host=192.168.1.10&port=47800&fp={}&code=ABCD2345",
                "a".repeat(64)
            )
        );
    }

    #[test]
    fn ipv6_literals_are_bracketed_in_the_uri() {
        let uri = pairing_uri("::1", 47800, &"a".repeat(64), "ABCD2345");
        assert!(uri.contains("host=[::1]&"));
    }

    #[test]
    fn host_characters_cannot_split_the_query() {
        let uri = pairing_uri("pc&code=evil", 47800, &"a".repeat(64), "ABCD2345");
        assert!(uri.contains("host=pc%26code%3Devil&"));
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
