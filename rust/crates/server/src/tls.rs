//! Self-signed TLS certificate generation, persistence and fingerprinting.

use anyhow::{Context, Result};
use rcgen::{CertificateParams, DnType, KeyPair};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::ServerConfig;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::fs;
use std::io::{BufReader, Write as _};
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
            match load_pem(&cert_path, &key_path) {
                Ok(pair) => pair,
                Err(err) => {
                    tracing::warn!(
                        %err,
                        path = %data_dir.display(),
                        "TLS certificate or key is unreadable; generating a new certificate; paired phones must be paired again"
                    );
                    write_new_identity(data_dir, &cert_path, &key_path, server_name)?
                }
            }
        } else {
            if cert_path.exists() || key_path.exists() {
                tracing::warn!(
                    path = %data_dir.display(),
                    "only one of cert.pem/key.pem exists; generating a new certificate; paired phones must be paired again"
                );
            }
            write_new_identity(data_dir, &cert_path, &key_path, server_name)?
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

/// Generates and stores a fresh certificate/key pair, replacing unusable files.
fn write_new_identity(
    data_dir: &Path,
    cert_path: &Path,
    key_path: &Path,
    server_name: &str,
) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)> {
    let generated = generate(server_name)?;
    fs::create_dir_all(data_dir)
        .with_context(|| format!("failed to create {}", data_dir.display()))?;
    write_synced(cert_path, generated.cert_pem.as_bytes())?;
    write_synced(key_path, generated.key_pem.as_bytes())?;
    tracing::info!(path = %data_dir.display(), "generated a self-signed TLS certificate");
    Ok((vec![generated.cert_der], generated.key_der))
}

fn write_synced(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file =
        fs::File::create(path).with_context(|| format!("failed to create {}", path.display()))?;
    file.write_all(bytes)
        .with_context(|| format!("failed to write {}", path.display()))?;
    file.sync_all()
        .with_context(|| format!("failed to flush {}", path.display()))?;
    Ok(())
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
        // A counter avoids collisions when two tests start within the same
        // coarse Windows clock tick.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("pc-remote-tls-{}-{seq}", std::process::id()));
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
    fn unreadable_tls_files_are_regenerated() {
        let dir = temp_dir();
        fs::write(dir.join("cert.pem"), "not a certificate").unwrap();
        fs::write(dir.join("key.pem"), "not a private key").unwrap();

        let first = TlsIdentity::load_or_create(&dir, "test-pc").expect("regenerate");
        assert_eq!(first.fingerprint.len(), 64);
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
