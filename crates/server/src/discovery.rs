//! mDNS/DNS-SD advertisement so the Android app can find this PC without
//! reading its address off a QR code.
//!
//! The service is published as `_pcremote._tcp.local.` with the certificate
//! fingerprint in the TXT record; the client still pairs with a QR code, but
//! after that it can follow the PC when its DHCP address changes.

use anyhow::{Context, Result};
use mdns_sd::{ServiceDaemon, ServiceInfo};

/// DNS-SD service type. Clients browse `_pcremote._tcp.`.
pub const SERVICE_TYPE: &str = "_pcremote._tcp.local.";

/// Keeps the advertised service alive for as long as the server runs.
pub struct Advertiser {
    daemon: ServiceDaemon,
    instance: String,
}

impl Advertiser {
    /// Publishes `port` and `fingerprint` under `instance` (the PC name).
    ///
    /// Only the LAN address from the pairing QR is published: advertising every
    /// host address would also expose `127.0.0.1` and IPv6, and the Android
    /// resolver hands the app just one of them.
    pub fn start(instance: &str, ip: &str, port: u16, fingerprint: &str) -> Result<Self> {
        let daemon = ServiceDaemon::new().context("failed to start the mDNS daemon")?;

        let mut properties = std::collections::HashMap::new();
        properties.insert("fp".to_owned(), fingerprint.to_owned());
        properties.insert("v".to_owned(), "1".to_owned());

        let host_name = format!("{}.local.", host_label(instance));
        let service = ServiceInfo::new(SERVICE_TYPE, instance, &host_name, ip, port, properties)
            .context("failed to build the mDNS service record")?;

        daemon
            .register(service)
            .context("failed to register the mDNS service")?;

        tracing::info!(
            service = SERVICE_TYPE,
            instance,
            ip,
            port,
            "advertising the server over mDNS"
        );
        Ok(Self {
            daemon,
            instance: instance.to_owned(),
        })
    }
}

impl Drop for Advertiser {
    fn drop(&mut self) {
        if let Err(err) = self.daemon.shutdown() {
            tracing::warn!(%err, instance = %self.instance, "failed to stop the mDNS daemon");
        }
    }
}

/// Turns "HOME-PC" into a valid DNS label ("home-pc").
fn host_label(name: &str) -> String {
    let label: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = label.trim_matches('-');
    if trimmed.is_empty() {
        "pc-remote".to_owned()
    } else {
        trimmed.chars().take(63).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_label_is_a_valid_dns_name() {
        assert_eq!(host_label("HOME-PC"), "home-pc");
        assert_eq!(host_label("Алекс-ПК"), "pc-remote");
        assert_eq!(host_label("  "), "pc-remote");
        assert_eq!(host_label("desk.top_1"), "desk-top-1");
    }
}
