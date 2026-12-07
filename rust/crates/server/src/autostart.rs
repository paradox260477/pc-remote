//! Start-at-sign-in registration through the per-user Windows `Run` key.
//!
//! The value points at this executable, so autostart follows the binary that
//! was used to enable it (debug builds included). A per-user key needs no
//! administrator rights and shows up in Task Manager → Startup.

use anyhow::Result;
#[cfg(windows)]
use std::path::Path;

/// `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` is the documented
/// per-user startup location.
#[cfg(windows)]
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Value name shown in Task Manager → Startup.
#[cfg(windows)]
const VALUE_NAME: &str = "PC Remote Server";

/// Command line written to the registry: the current executable, optionally
/// started without a tray icon.
#[cfg(windows)]
pub fn command_line(no_tray: bool) -> Result<String> {
    use anyhow::Context;

    let exe = std::env::current_exe().context("failed to locate the server executable")?;
    let mut command = format!("\"{}\"", exe.display());
    if no_tray {
        command.push_str(" --no-tray");
    }
    Ok(command)
}

/// The registered command line, if autostart is on.
#[cfg(windows)]
pub fn entry() -> Option<String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN_KEY)
        .and_then(|key| key.get_value::<String, _>(VALUE_NAME))
        .ok()
}

/// Repoints an existing autostart entry at this executable.
///
/// The entry stores an absolute path, so a moved or reinstalled binary would
/// otherwise start the old copy (or nothing). The user's tray preference is
/// kept. Returns the new command line when it changed.
#[cfg(windows)]
pub fn sync_current(_no_tray: bool) -> Result<Option<String>> {
    use anyhow::Context;

    let Some(stored) = entry() else {
        return Ok(None);
    };
    let current = std::env::current_exe().context("failed to locate the server executable")?;
    let stored_tray = !stored.contains("--no-tray");
    // Only the executable path is compared: the tray preference belongs to the
    // user, so a differing `--no-tray` must not rewrite the registry on every
    // start (which also logged a bogus "stale entry" line each time).
    let same_binary = quoted_path(&stored)
        .map(|path| paths_equal(Path::new(path), &current))
        .unwrap_or(false);
    if same_binary {
        return Ok(None);
    }

    let command = enable(!stored_tray)?;
    Ok(Some(command))
}

/// Path inside a quoted registry command line (`"C:\a b\x.exe" --no-tray`).
#[cfg(windows)]
fn quoted_path(command: &str) -> Option<&str> {
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        return rest.find('"').map(|end| &rest[..end]);
    }
    command.split_whitespace().next()
}

#[cfg(windows)]
fn paths_equal(a: &Path, b: &Path) -> bool {
    let normalize = |path: &Path| {
        std::fs::canonicalize(path)
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .into_owned()
    };
    normalize(a).eq_ignore_ascii_case(&normalize(b))
}

/// Whether an autostart value exists for this user.
#[cfg(windows)]
pub fn is_enabled() -> bool {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN_KEY)
        .and_then(|key| key.get_value::<String, _>(VALUE_NAME))
        .is_ok()
}

/// Registers the current executable and returns the command line it stored.
#[cfg(windows)]
pub fn enable(no_tray: bool) -> Result<String> {
    use anyhow::Context;
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let command = command_line(no_tray)?;
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(RUN_KEY)
        .context("failed to open the Run registry key")?
        .0;
    key.set_value(VALUE_NAME, &command)
        .context("failed to write the autostart value")?;
    Ok(command)
}

/// Removes the autostart value. Missing keys and values are not an error.
#[cfg(windows)]
pub fn disable() -> Result<()> {
    use anyhow::Context;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
    use winreg::RegKey;

    let key = match RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_READ | KEY_WRITE)
    {
        Ok(key) => key,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err).context("failed to open the Run registry key"),
    };
    match key.delete_value(VALUE_NAME) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err).context("failed to remove the autostart value"),
    }
}

#[cfg(not(windows))]
pub fn command_line(_no_tray: bool) -> Result<String> {
    anyhow::bail!("autostart is only implemented on Windows")
}

#[cfg(not(windows))]
pub fn entry() -> Option<String> {
    None
}

#[cfg(not(windows))]
pub fn sync_current(_no_tray: bool) -> Result<Option<String>> {
    Ok(None)
}

#[cfg(not(windows))]
pub fn is_enabled() -> bool {
    false
}

#[cfg(not(windows))]
pub fn enable(_no_tray: bool) -> Result<String> {
    anyhow::bail!("autostart is only implemented on Windows")
}

#[cfg(not(windows))]
pub fn disable() -> Result<()> {
    anyhow::bail!("autostart is only implemented on Windows")
}
