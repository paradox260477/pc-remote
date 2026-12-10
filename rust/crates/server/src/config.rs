//! Runtime configuration: built-in defaults, `config.toml` and CLI overrides.

use serde::Deserialize;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};

/// File name of the optional configuration inside the data directory.
pub const CONFIG_FILE: &str = "config.toml";

/// Folder under Downloads that receives files from the phone.
pub const RECEIVE_DIR_NAME: &str = "PC Remote";

/// Written on first run; every key is commented out, so it changes nothing
/// until the user edits it.
const TEMPLATE: &str = "\
# PC Remote server configuration.
# Command-line flags win over these values; unset keys use the defaults below.

# port = 47800                # listening port
# bind = \"0.0.0.0\"          # bind address; 127.0.0.1 limits the server to this PC
# name = \"MY-PC\"            # name shown on the phone; defaults to COMPUTERNAME
# log_level = \"info\"        # error, warn, info, debug or trace
";

/// Effective server configuration.
#[derive(Clone)]
pub struct Config {
    pub bind: IpAddr,
    pub port: u16,
    pub server_name: String,
    /// Directory for `cert.pem`, `key.pem`, `devices.json`, `config.toml` and logs.
    pub data_dir: PathBuf,
    /// Directory that receives files sent by the phone.
    pub receive_dir: PathBuf,
    pub log_level: String,
}

impl Config {
    pub fn new(server_name: impl Into<String>, data_dir: impl Into<PathBuf>) -> Self {
        Self {
            bind: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            port: protocol::DEFAULT_PORT,
            server_name: server_name.into(),
            data_dir: data_dir.into(),
            receive_dir: default_receive_dir(),
            log_level: "info".to_owned(),
        }
    }

    /// Rejects values that would produce an unusable advertisement (port 0
    /// binds an ephemeral port but the QR would still say 0).
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.port != 0, "port must be between 1 and 65535");
        Ok(())
    }

    /// `%APPDATA%\pc-remote` on Windows, an XDG-style directory elsewhere.
    pub fn default_data_dir() -> PathBuf {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata).join("pc-remote");
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("pc-remote");
        }
        PathBuf::from("pc-remote-data")
    }

    /// `Downloads\PC Remote` for the current user. `PC_REMOTE_DOWNLOAD_DIR`
    /// overrides it, which is also how tests keep uploads out of the real
    /// Downloads folder.
    pub fn default_receive_dir() -> PathBuf {
        default_receive_dir()
    }
}

fn default_receive_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("PC_REMOTE_DOWNLOAD_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Some(home) = std::env::var_os("USERPROFILE") {
        return PathBuf::from(home).join("Downloads").join(RECEIVE_DIR_NAME);
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join("Downloads").join(RECEIVE_DIR_NAME);
    }
    PathBuf::from(RECEIVE_DIR_NAME)
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("bind", &self.bind)
            .field("port", &self.port)
            .field("server_name", &self.server_name)
            .field("data_dir", &self.data_dir)
            .field("receive_dir", &self.receive_dir)
            .field("log_level", &self.log_level)
            .finish()
    }
}

/// Values read from `config.toml`. Every key is optional.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileConfig {
    pub port: Option<u16>,
    pub bind: Option<IpAddr>,
    pub name: Option<String>,
    pub log_level: Option<String>,
}

impl FileConfig {
    /// Reads `<data_dir>/config.toml`, writing the commented template on first
    /// run. A broken file is reported as an error; callers keep the defaults.
    pub fn load(data_dir: &Path) -> Result<Self, String> {
        let path = data_dir.join(CONFIG_FILE);
        if !path.exists() {
            if let Err(err) = write_template(data_dir) {
                return Err(format!("failed to create {}: {err}", path.display()));
            }
            return Ok(Self::default());
        }

        let text = std::fs::read_to_string(&path)
            .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
        toml::from_str(&text).map_err(|err| format!("invalid {}: {err}", path.display()))
    }
}

fn write_template(data_dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(data_dir)?;
    std::fs::write(data_dir.join(CONFIG_FILE), TEMPLATE)
}

/// Loads `config.toml` for the caller, logging a broken file instead of
/// failing: the server keeps running with the remaining sources.
pub fn load_file_config(data_dir: &Path) -> FileConfig {
    match FileConfig::load(data_dir) {
        Ok(file) => file,
        Err(err) => {
            tracing::error!(%err, "configuration file ignored");
            FileConfig::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        // A counter, not the clock: parallel tests used to collide on the
        // coarse Windows timer and share one config.toml.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("pc-remote-config-{}-{seq}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn missing_file_is_written_as_a_template_and_parses_as_defaults() {
        let dir = temp_dir();
        let file = FileConfig::load(&dir).unwrap();
        assert!(file.port.is_none());
        assert!(dir.join(CONFIG_FILE).exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn values_are_read() {
        let dir = temp_dir();
        std::fs::write(
            dir.join(CONFIG_FILE),
            "port = 47999\nbind = \"127.0.0.1\"\nname = \"DESK\"\nlog_level = \"debug\"\n",
        )
        .unwrap();
        let file = FileConfig::load(&dir).unwrap();
        assert_eq!(file.port, Some(47999));
        assert_eq!(file.bind, Some(IpAddr::V4(Ipv4Addr::LOCALHOST)));
        assert_eq!(file.name.as_deref(), Some("DESK"));
        assert_eq!(file.log_level.as_deref(), Some("debug"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn port_zero_is_rejected() {
        let mut config = Config::new("DESK", "/tmp/pc-remote");
        config.port = 0;
        assert!(config.validate().is_err());
        config.port = 47800;
        assert!(config.validate().is_ok());
    }

    #[test]
    fn unknown_keys_are_an_error() {
        let dir = temp_dir();
        std::fs::write(dir.join(CONFIG_FILE), "surprise = 1\n").unwrap();
        assert!(FileConfig::load(&dir).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
