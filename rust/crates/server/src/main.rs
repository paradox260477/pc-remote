//! PC Remote server entry point.
//!
//! Linked as a Windows GUI application: the tray and the Run key start it
//! without a console window. CLI runs borrow the parent terminal's console
//! through [`console::attach`], so `--version`, `--help`, `--pair` and
//! `--install-autostart` still print.
#![cfg_attr(windows, windows_subsystem = "windows")]

use anyhow::Context;
use clap::Parser;
use pc_remote_server::config::{load_file_config, Config, FileConfig};
use pc_remote_server::devices::DeviceStore;
use pc_remote_server::pairing;
use pc_remote_server::tls::TlsIdentity;
use pc_remote_server::{
    autostart, console, discovery, logging, net, single_instance, state::ServerState, tray,
};
use platform::PlatformHandle;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

#[derive(Debug, Parser)]
#[command(
    name = "pc-remote-server",
    version,
    about = "PC Remote server: control this PC from an Android phone"
)]
struct Args {
    /// Listening port (default: config.toml, then 47800).
    #[arg(long)]
    port: Option<u16>,
    /// Bind address (default: config.toml, then all interfaces).
    #[arg(long)]
    bind: Option<IpAddr>,
    /// Name shown on the client (default: config.toml, then COMPUTERNAME).
    #[arg(long)]
    name: Option<String>,
    /// Data directory (certificates, paired devices, config.toml, logs).
    #[arg(long, value_name = "PATH")]
    data_dir: Option<PathBuf>,
    /// Open a pairing window on startup and print the QR code.
    #[arg(long)]
    pair: bool,
    /// Log verbosity: error, warn, info, debug, trace (default: config.toml, then info).
    #[arg(long, value_name = "LEVEL")]
    log_level: Option<String>,
    /// Run headless without the tray icon.
    #[arg(long)]
    no_tray: bool,
    /// Register the server in the per-user Run key and exit.
    #[arg(long)]
    install_autostart: bool,
    /// Remove the sign-in autostart entry and exit.
    #[arg(long)]
    remove_autostart: bool,
    /// Print paired devices and exit.
    #[arg(long)]
    list_devices: bool,
    /// Revoke a paired device by its id, or `all`, and exit.
    #[arg(long, value_name = "DEVICE_ID")]
    unpair: Option<String>,
}

#[tokio::main]
async fn main() -> ExitCode {
    // Must happen before parsing: --help/--version are printed straight to the
    // console the terminal gave us (std handles are useless in a GUI process).
    let has_console = console::init();
    let args = match Args::try_parse() {
        Ok(args) => args,
        Err(err) => {
            // clap renders --help/--version as "errors" that exit successfully.
            if err.use_stderr() {
                console::eprint(&err.to_string());
                return ExitCode::from(2);
            }
            console::print(&err.to_string());
            return ExitCode::SUCCESS;
        }
    };
    let data_dir = args
        .data_dir
        .clone()
        .unwrap_or_else(Config::default_data_dir);
    let no_tray = args.no_tray;

    // config.toml is read first: it can change the log level, so it must be
    // in hand before the subscriber is installed.
    let file = load_file_config(&data_dir);
    let log_level = args
        .log_level
        .clone()
        .or_else(|| file.log_level.clone())
        .unwrap_or_else(|| "info".to_owned());
    let _log = logging::init(&data_dir, &log_level, has_console);

    match run(args, data_dir.clone(), file, has_console).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            report_fatal(&err, &data_dir, no_tray);
            ExitCode::FAILURE
        }
    }
}

async fn run(
    mut args: Args,
    data_dir: PathBuf,
    file: FileConfig,
    has_console: bool,
) -> anyhow::Result<()> {
    // Autostart management is a one-shot command: it does not need the state,
    // the certificate or the listener.
    if args.install_autostart {
        let command = autostart::enable(args.no_tray).context("failed to enable autostart")?;
        console::println(&format!("Autostart enabled: {command}"));
        return Ok(());
    }
    if args.remove_autostart {
        autostart::disable().context("failed to disable autostart")?;
        console::println("Autostart disabled");
        return Ok(());
    }

    if args.list_devices || args.unpair.is_some() {
        run_device_admin(&data_dir, args.list_devices, args.unpair.as_deref())?;
        return Ok(());
    }

    // The Run value stores an absolute path: follow the binary when it moved.
    match autostart::sync_current(args.no_tray) {
        Ok(Some(command)) => {
            tracing::info!(%command, "updated the stale autostart entry")
        }
        Ok(None) => {}
        Err(err) => tracing::warn!(%err, "failed to update the autostart entry"),
    }

    let server_name =
        args.name.take().or(file.name).unwrap_or_else(|| {
            std::env::var("COMPUTERNAME").unwrap_or_else(|_| "pc-remote".into())
        });

    let mut config = Config::new(server_name, data_dir.clone());
    config.bind = args
        .bind
        .or(file.bind)
        .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
    config.port = args.port.or(file.port).unwrap_or(protocol::DEFAULT_PORT);
    config.log_level = args
        .log_level
        .take()
        .or(file.log_level)
        .unwrap_or_else(|| "info".to_owned());
    config.validate().context("invalid configuration")?;

    tracing::info!(
        port = config.port,
        bind = %config.bind,
        server_name = %config.server_name,
        data_dir = %config.data_dir.display(),
        no_tray = args.no_tray,
        autostart = autostart::is_enabled(),
        console = has_console,
        "starting pc-remote server"
    );

    // Autostart can meet a server that is already running: hand the window over
    // to that instance instead of competing for the port.
    let mut instance = match single_instance::acquire(&config.data_dir)
        .context("failed to check for a running instance")?
    {
        Some(instance) => instance,
        None => {
            let showed = single_instance::request_show(&config.data_dir);
            tracing::info!(showed, "another server instance is running; exiting");
            console::println(if showed {
                "PC Remote уже запущен — окно открыто в работающем экземпляре."
            } else {
                "PC Remote уже запущен (без окна сопряжения)."
            });
            return Ok(());
        }
    };

    let backend = platform::create_platform();
    let platform = PlatformHandle::spawn(backend);
    let state = ServerState::new(platform, config.clone()).context("failed to load state")?;
    let tls = TlsIdentity::load_or_create(&data_dir, &config.server_name)
        .context("failed to prepare TLS")?;

    // A port that another program already owns is the most common startup
    // failure; name the address explicitly so the dialog is actionable. An
    // explicit bind address is also the address the phone should use.
    let host = match config.bind {
        IpAddr::V4(ip) if !ip.is_unspecified() => ip.to_string(),
        IpAddr::V6(ip) if !ip.is_unspecified() => ip.to_string(),
        _ => pairing::local_ipv4()
            .map(|ip| ip.to_string())
            .unwrap_or_else(|| "127.0.0.1".to_owned()),
    };
    let loopback = host
        .parse::<IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false);

    if args.pair {
        print_pairing(&state, &tls.fingerprint, &host)?;
    }

    // Published for the Android app; a loopback-only host has nothing to
    // advertise on the LAN.
    let _advertiser = if loopback {
        None
    } else {
        match discovery::Advertiser::start(
            &config.server_name,
            &host,
            config.port,
            &tls.fingerprint,
        ) {
            Ok(advertiser) => Some(advertiser),
            Err(err) => {
                tracing::warn!(%err, "mDNS advertisement is unavailable");
                None
            }
        }
    };

    // The tray owns pairing: the window can open a fresh code at any moment and
    // asks the server to shut down when the user picks "Выход".
    // Received files are announced by the tray window; headless runs skip it.
    let (alert_tx, alert_rx) = std::sync::mpsc::channel();
    let quit = if args.no_tray {
        None
    } else {
        state.set_file_alerts(alert_tx);
        tray::spawn(
            Arc::clone(&state),
            host,
            tls.fingerprint.clone(),
            instance.take_show(),
            alert_rx,
        )
    };
    if quit.is_some() {
        tracing::info!("tray icon is running");
    }

    tokio::select! {
        result = net::run(state, tls) => result.context("server failed"),
        _ = tokio::signal::ctrl_c() => {
            tracing::info!("ctrl+c received, shutting down");
            Ok(())
        }
        _ = wait_for_quit(quit) => {
            tracing::info!("quit requested from the tray, shutting down");
            Ok(())
        }
    }
}

/// Lists or revokes paired devices without starting the server.
fn run_device_admin(data_dir: &Path, list: bool, unpair: Option<&str>) -> anyhow::Result<()> {
    let store =
        DeviceStore::load(data_dir.join("devices.json")).context("failed to load devices.json")?;

    if list {
        let devices = store.list();
        if devices.is_empty() {
            console::println("No paired devices.");
        }
        for device in devices {
            console::println(&format!(
                "{}  {}  paired_at={}",
                device.device_id, device.name, device.paired_at
            ));
        }
    }

    if let Some(id) = unpair {
        if id.eq_ignore_ascii_case("all") {
            store.remove_all().context("failed to revoke devices")?;
            console::println("All paired devices removed.");
        } else if store.remove(id).context("failed to revoke device")? {
            console::println(&format!("Removed device {id}."));
        } else {
            console::println(&format!("Device {id} was not paired."));
        }
    }
    Ok(())
}

/// Resolves when the tray asks to quit; never resolves when no tray is running.
async fn wait_for_quit(quit: Option<tokio::sync::oneshot::Receiver<()>>) {
    match quit {
        Some(rx) => {
            let _ = rx.await;
        }
        None => std::future::pending::<()>().await,
    }
}

/// Opens a pairing window and shows the QR/URI to the person at the PC.
///
/// The code is printed to the terminal, never logged through `tracing`.
fn print_pairing(state: &ServerState, fingerprint: &str, host: &str) -> anyhow::Result<()> {
    let code = state.pairing.open();
    let uri = pairing::pairing_uri(host, state.config.port, fingerprint, &code);

    console::println(&format!(
        "\nPairing window open for {} seconds.\nScan this QR from the Android app:\n",
        protocol::PAIRING_WINDOW.as_secs()
    ));
    console::println(&pairing::render_unicode(&uri)?);
    console::println(&format!("URI: {uri}\n"));

    let image = state.config.data_dir.join("pairing-qr.bmp");
    match pairing::write_bmp(&uri, &image, 8) {
        Ok(()) => console::println(&format!("QR image: {}\n", image.display())),
        Err(err) => tracing::warn!(%err, "failed to write the QR image"),
    }
    Ok(())
}

/// Makes a startup failure visible.
///
/// Started from the Run key there is no console, so the user would otherwise
/// see nothing at all. The full cause chain goes to the log file, the console
/// and — with a tray — to a message box.
fn report_fatal(err: &anyhow::Error, data_dir: &Path, no_tray: bool) {
    let message = format!("{err:#}");
    tracing::error!(error = %message, "server stopped");
    console::eprintln(&format!("pc-remote: {message}"));

    if no_tray {
        return;
    }
    let hint = format!(
        "{message}\n\nПодробности: {}",
        logging::log_dir(data_dir).display()
    );
    message_box("PC Remote — ошибка запуска", &hint);
}

#[cfg(windows)]
fn message_box(title: &str, text: &str) {
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    let title = wide(title);
    let text = wide(text);
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        )
    };
}

#[cfg(not(windows))]
fn message_box(_title: &str, _text: &str) {}
