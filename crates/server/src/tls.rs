//! Self-signed TLS certificate generation, persistence and fingerprinting.

use anyhow::{Context, Result};
use rcgen::{CertificateParams, DnType, KeyPair};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::ServerConfig;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::fs;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Once};
use tokio_rustls::TlsAcceptor;

/// Installs the ring crypto provider exactly once per process.
///
/// `ring::default_provider()` is deprecated in rustls 0.23.48 in favour of the
/// post-quantum `aws-lc-rs` provider, which this project does not build (it
/// needs a C toolchain). Installing it explicitly keeps the provider choice
/// independent of rustls' feature inference.
#[allow(deprecated)]
pub fn init_crypto() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        // Ignore the error: another component may have installed a provider.
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// A ready TLS acceptor plus the SHA-256 fingerprint of its leaf certificate.
pub struct TlsIdentity {
    pub acceptor: TlsAcceptor,
    pub fingerprint: String,
}

impl TlsIdentity {
    /// Loads `cert.pem`/`key.pem` from `data_dir`, generating them on first run.
    ///
    /// The certificate is self-signed and includes the machine name, localhost
    /// and the current local IPv4 addresses. Clients pin the SHA-256
    /// fingerprint, so IP changes do not invalidate existing pairings.
    pub fn load_or_create(data_dir: &Path, server_name: &str) -> Result<Self> {
        init_crypto();

        let cert_path = data_dir.join("cert.pem");
        let key_path = data_dir.join("key.pem");

        let (certs, key) = if cert_path.exists() && key_path.exists() {
            load_pem(&cert_path, &key_path)?
        } else {
            let generated = generate(server_name)?;
            fs::create_dir_all(data_dir)
                .with_context(|| format!("failed to create {}", data_dir.display()))?;
            fs::write(&cert_path, &generated.cert_pem)
                .with_context(|| format!("failed to write {}", cert_path.display()))?;
            fs::write(&key_path, &generated.key_pem)
                .with_context(|| format!("failed to write {}", key_path.display()))?;
            tracing::info!(path = %data_dir.display(), "generated a self-signed TLS certificate");
            (vec![generated.cert_der], generated.key_der)
        };

        let fingerprint = fingerprint(&certs[0]);
        let config = ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .context("invalid TLS certificate or key")?;

        Ok(Self {
            acceptor: TlsAcceptor::from(Arc::new(config)),
            fingerprint,
        })
    }
}

struct Generated {
    cert_pem: String,
    key_pem: String,
    cert_der: CertificateDer<'static>,
    key_der: PrivateKeyDer<'static>,
}

fn generate(server_name: &str) -> Result<Generated> {
    let mut names = vec![
        "localhost".to_owned(),
        "127.0.0.1".to_owned(),
        "::1".to_owned(),
    ];
    if !server_name.is_empty() && !names.contains(&server_name.to_owned()) {
        names.push(server_name.to_owned());
    }
    if let Some(ip) = crate::pairing::local_ipv4() {
        let ip = ip.to_string();
        if !names.contains(&ip) {
            names.push(ip);
        }
    }

    let mut params = CertificateParams::new(names)?;
    params.distinguished_name.push(
        DnType::CommonName,
        if server_name.is_empty() {
            "PC Remote"
        } else {
            server_name
        },
    );
    let key_pair = KeyPair::generate()?;
    let cert = params.self_signed(&key_pair)?;

    let cert_pem = cert.pem();
    let key_pem = key_pair.serialize_pem();
    let cert_der = cert.der().clone();
    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_pair.serialize_der()));

    Ok(Generated {
        cert_pem,
        key_pem,
        cert_der,
        key_der,
    })
}

fn load_pem(
    cert_path: &PathBuf,
    key_path: &PathBuf,
) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)> {
    let cert_file = fs::File::open(cert_path)
        .with_context(|| format!("failed to open {}", cert_path.display()))?;
    let certs: Vec<CertificateDer<'static>> = rustls_pemfile::certs(&mut BufReader::new(cert_file))
        .collect::<Result<_, _>>()
        .context("invalid certificate PEM")?;
    if certs.is_empty() {
        anyhow::bail!("{} contains no certificates", cert_path.display());
    }

    let key_file = fs::File::open(key_path)
        .with_context(|| format!("failed to open {}", key_path.display()))?;
    let key = rustls_pemfile::private_key(&mut BufReader::new(key_file))
        .context("invalid private key PEM")?
        .context("no private key in key.pem")?;

    Ok((certs, key))
}

/// Lowercase hex SHA-256 of a DER certificate; this is what the QR carries.
pub fn fingerprint(cert: &CertificateDer<'_>) -> String {
    let digest = Sha256::digest(cert.as_ref());
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pc-remote-tls-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn certificate_is_created_and_reused() {
        let dir = temp_dir();
        let first = TlsIdentity::load_or_create(&dir, "test-pc").unwrap();
        assert_eq!(first.fingerprint.len(), 64);
        assert!(first.fingerprint.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(dir.join("cert.pem").exists());
        assert!(dir.join("key.pem").exists());

        let second = TlsIdentity::load_or_create(&dir, "test-pc").unwrap();
        assert_eq!(first.fingerprint, second.fingerprint);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn different_directories_get_different_certificates() {
        let a = TlsIdentity::load_or_create(&temp_dir(), "a").unwrap();
        let b = TlsIdentity::load_or_create(&temp_dir(), "b").unwrap();
        assert_ne!(a.fingerprint, b.fingerprint);
    }
}
