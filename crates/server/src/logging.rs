//! Logging setup: human-readable progress on the console and a rotating log
//! file in `<data-dir>/logs`, plus a panic hook so a crash leaves a record.
//!
//! Tokens, pairing codes and clipboard contents must never be logged; the
//! WebSocket libraries are capped at `warn` for that reason.

use std::path::Path;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{fmt, Layer};

/// Daily files, at most two weeks of history.
const MAX_LOG_FILES: usize = 14;

/// Keeps the background writer alive; dropping it flushes the last lines.
pub struct LogGuard {
    _worker: Option<WorkerGuard>,
}

/// Installs the subscriber and the panic hook.
///
/// A log directory that cannot be created disables file logging instead of
/// preventing the server from starting. `console` is false for a silent start
/// from the Run key, where writing to stdout would go nowhere.
pub fn init(data_dir: &Path, level: &str, console: bool) -> LogGuard {
    // `tungstenite` logs raw frames at TRACE, which would expose the `hello`
    // token and the `pair` code. Cap them regardless of the requested level.
    let spec = format!("{level},tungstenite=warn,tokio_tungstenite=warn");
    let filter = || {
        tracing_subscriber::EnvFilter::try_new(&spec).unwrap_or_else(|_| {
            tracing_subscriber::EnvFilter::new("info,tungstenite=warn,tokio_tungstenite=warn")
        })
    };

    let stdout_layer = console.then(|| {
        fmt::layer()
            .with_ansi(crate::console::is_console())
            .with_writer(crate::console::Writer::default())
            .with_filter(filter())
    });

    let file = open_file(data_dir);
    match (file, stdout_layer) {
        (Some((writer, guard)), Some(stdout_layer)) => {
            let file_layer = fmt::layer()
                .with_ansi(false)
                .with_writer(writer)
                .with_filter(filter());
            tracing_subscriber::registry()
                .with(stdout_layer)
                .with(file_layer)
                .init();
            install_panic_hook();
            LogGuard {
                _worker: Some(guard),
            }
        }
        (Some((writer, guard)), None) => {
            let file_layer = fmt::layer()
                .with_ansi(false)
                .with_writer(writer)
                .with_filter(filter());
            tracing_subscriber::registry().with(file_layer).init();
            install_panic_hook();
            LogGuard {
                _worker: Some(guard),
            }
        }
        (None, Some(stdout_layer)) => {
            tracing_subscriber::registry().with(stdout_layer).init();
            install_panic_hook();
            LogGuard { _worker: None }
        }
        (None, None) => {
            tracing_subscriber::registry().init();
            install_panic_hook();
            LogGuard { _worker: None }
        }
    }
}

/// Directory that receives `pc-remote.log.*` files.
pub fn log_dir(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join("logs")
}

fn open_file(
    data_dir: &Path,
) -> Option<(tracing_appender::non_blocking::NonBlocking, WorkerGuard)> {
    let dir = log_dir(data_dir);
    if let Err(err) = std::fs::create_dir_all(&dir) {
        eprintln!(
            "pc-remote: file logging disabled, failed to create {}: {err}",
            dir.display()
        );
        return None;
    }

    let appender = match RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("pc-remote")
        .filename_suffix("log")
        .max_log_files(MAX_LOG_FILES)
        .build(&dir)
    {
        Ok(appender) => appender,
        Err(err) => {
            eprintln!(
                "pc-remote: file logging disabled, failed to open {}: {err}",
                dir.display()
            );
            return None;
        }
    };
    let (writer, guard) = tracing_appender::non_blocking(appender);
    Some((writer, guard))
}

/// Reports panics through `tracing` before the default hook prints them.
fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|location| format!("{}:{}", location.file(), location.line()))
            .unwrap_or_else(|| "unknown".to_owned());
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .map(|text| (*text).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "non-string panic payload".to_owned());
        tracing::error!(location = %location, payload = %payload, "panic");
        previous(info);
    }));
}
