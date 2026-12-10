//! Debug CLI for the PC Remote server.
//!
//! Connects over WSS and pins the server certificate by its SHA-256
//! fingerprint (printed by the server at startup). A device must be paired
//! first; the token is stored in `test-client-token.json` (or passed with
//! `--token`).

use anyhow::{bail, Context};
use clap::{Parser, Subcommand, ValueEnum};
use futures_util::{SinkExt, StreamExt};
use protocol::{
    Action, Button, ClientMsg, MediaKey, PowerAction, ServerMsg, DEFAULT_PORT, PROTOCOL_VERSION,
};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::client::TlsStream;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{client_async, WebSocketStream};

type Ws = WebSocketStream<TlsStream<TcpStream>>;

/// Verifies the server certificate by its SHA-256 fingerprint, the same value
/// the Android client gets from the pairing QR. Chain building and hostname
/// checks are skipped: the certificate is self-signed and may not list the
/// current LAN IP.
#[derive(Debug)]
struct PinnedFingerprint {
    fingerprint: String,
    algorithms: rustls::crypto::WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for PinnedFingerprint {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let actual = hex(&Sha256::digest(end_entity.as_ref()));
        if actual == self.fingerprint {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(format!(
                "certificate fingerprint mismatch: expected {}, got {actual}",
                self.fingerprint
            )))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

fn normalize_fingerprint(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_ascii_whitespace() && *c != ':')
        .flat_map(char::to_lowercase)
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

async fn connect(args: &Args) -> anyhow::Result<Ws> {
    let fingerprint = normalize_fingerprint(&args.fp);
    anyhow::ensure!(
        fingerprint.len() == 64 && fingerprint.chars().all(|c| c.is_ascii_hexdigit()),
        "--fp must be the 64-character SHA-256 certificate fingerprint printed by the server"
    );

    #[allow(deprecated)] // ring-only build; see crates/server/src/tls.rs
    let provider = rustls::crypto::ring::default_provider();
    let config = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedFingerprint {
            fingerprint,
            algorithms: provider.signature_verification_algorithms,
        }))
        .with_no_client_auth();

    let url = format!("wss://{}:{}/ws", args.host, args.port);
    let request = url
        .as_str()
        .into_client_request()
        .with_context(|| format!("invalid url {url}"))?;

    let tcp = TcpStream::connect((args.host.as_str(), args.port))
        .await
        .with_context(|| format!("failed to connect to {}:{}", args.host, args.port))?;
    let _ = tcp.set_nodelay(true);
    let server_name = ServerName::try_from(args.host.clone())
        .with_context(|| format!("invalid server name {}", args.host))?;
    let tls = TlsConnector::from(Arc::new(config))
        .connect(server_name, tcp)
        .await
        .context("TLS handshake failed; check --fp")?;

    let (ws, _response) = client_async(request, tls)
        .await
        .with_context(|| format!("failed to open websocket at {url}"))?;
    Ok(ws)
}

const ACK_TIMEOUT: Duration = Duration::from_secs(3);
const HANDSHAKE_TIMEOUT: Duration = protocol::HANDSHAKE_TIMEOUT;

#[derive(Debug, Parser)]
#[command(
    name = "test-client",
    version,
    about = "Command-line client for a PC Remote server"
)]
struct Args {
    /// Server host or IP.
    #[arg(long)]
    host: String,
    /// Server port.
    #[arg(long, default_value_t = DEFAULT_PORT)]
    port: u16,
    /// Pinned SHA-256 certificate fingerprint (hex). Printed by the server.
    #[arg(long, value_name = "HEX")]
    fp: String,
    /// Development token (overrides the token file).
    #[arg(long)]
    token: Option<String>,
    /// Where to store the device id and token.
    #[arg(long)]
    token_file: Option<PathBuf>,
    /// Increase log verbosity.
    #[arg(short, long, action = clap::ArgAction::Count)]
    verbose: u8,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Pair with a one-time code from the QR.
    Pair {
        #[arg(long)]
        code: String,
        #[arg(long, default_value = "test-client")]
        name: String,
    },
    /// Set the volume (0-100).
    Volume { value: u8 },
    /// Enable or disable mute.
    Mute { state: OnOff },
    /// Power action.
    Power { action: PowerArg },
    /// Relative mouse movement.
    MouseMove {
        #[arg(allow_hyphen_values = true)]
        dx: i16,
        #[arg(allow_hyphen_values = true)]
        dy: i16,
    },
    /// Mouse click.
    Click { btn: ButtonArg },
    /// Print incoming state messages until interrupted.
    Watch,
    /// Print the text currently in the PC clipboard.
    Clipboard,
    /// Replace the PC clipboard with the given text.
    ClipboardSet { text: String },
    /// Press a media transport key.
    Media { key: MediaArg },
    /// Keep the PC awake (on) or let it sleep again (off).
    Awake { state: OnOff },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum OnOff {
    On,
    Off,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum PowerArg {
    Shutdown,
    Sleep,
    #[value(name = "display_off", alias = "display-off")]
    DisplayOff,
    Lock,
    Reboot,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum MediaArg {
    #[value(name = "play_pause", alias = "play-pause")]
    PlayPause,
    Next,
    Prev,
    Stop,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ButtonArg {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Stored {
    device_id: Option<String>,
    token: Option<String>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let token_path = args
        .token_file
        .clone()
        .unwrap_or_else(|| PathBuf::from("test-client-token.json"));
    let mut stored = load_stored(&token_path);

    if args.verbose > 0 {
        eprintln!("connecting to {}:{}", args.host, args.port);
    }

    let mut ws = connect(&args).await?;

    let device_id = stored
        .device_id
        .clone()
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    stored.device_id = Some(device_id.clone());
    save_stored(&token_path, &stored)?;

    match &args.command {
        Command::Pair { code, name } => {
            let pair = ClientMsg::Pair {
                ver: PROTOCOL_VERSION,
                device_id: device_id.clone(),
                device_name: name.clone(),
                code: code.clone(),
            };
            send(&mut ws, &pair).await?;
            match recv(&mut ws, HANDSHAKE_TIMEOUT).await? {
                ServerMsg::Paired { token } => {
                    stored.token = Some(token.clone());
                    save_stored(&token_path, &stored)?;
                    println!("paired; token saved to {}", token_path.display());
                }
                ServerMsg::Error { code, msg, .. } => bail!("pairing failed: {code} ({msg})"),
                other => bail!("unexpected reply to pair: {other:?}"),
            }
            await_welcome(&mut ws).await?;
        }
        _ => {
            let token = args
                .token
                .clone()
                .or(stored.token.clone())
                .with_context(|| {
                    format!(
                        "no token for this device; run `pair --code <code>` first or pass --token \
                         (stored in {})",
                        token_path.display()
                    )
                })?;
            let hello = ClientMsg::Hello {
                ver: PROTOCOL_VERSION,
                device_id,
                token,
            };
            send(&mut ws, &hello).await?;
            await_welcome(&mut ws).await?;
            run_command(&mut ws, &args.command).await?;
        }
    }

    ws.close(None).await.ok();
    Ok(())
}

async fn await_welcome(ws: &mut Ws) -> anyhow::Result<()> {
    match recv(ws, HANDSHAKE_TIMEOUT).await? {
        ServerMsg::Welcome {
            ver,
            server_name,
            os,
        } => {
            println!("welcome ver={ver} server={server_name} os={os}");
        }
        ServerMsg::Error { code, msg, .. } => bail!("authentication failed: {code} ({msg})"),
        other => bail!("unexpected reply to hello: {other:?}"),
    }

    // The server sends the initial state right after welcome.
    match recv(ws, Duration::from_secs(2)).await {
        Ok(ServerMsg::State { volume, muted }) => println!("state volume={volume} muted={muted}"),
        Ok(other) => println!("{other:?}"),
        Err(_) => {}
    }
    Ok(())
}

async fn run_command(ws: &mut Ws, command: &Command) -> anyhow::Result<()> {
    let id = 1;
    match command {
        Command::Volume { value } => {
            send(
                ws,
                &ClientMsg::VolumeSet {
                    value: *value,
                    id: Some(id),
                },
            )
            .await?;
            await_ack(ws, id).await?;
        }
        Command::Mute { state } => {
            send(
                ws,
                &ClientMsg::VolumeMute {
                    on: matches!(state, OnOff::On),
                    id: Some(id),
                },
            )
            .await?;
            await_ack(ws, id).await?;
        }
        Command::Power { action } => {
            let action = match action {
                PowerArg::Shutdown => PowerAction::Shutdown,
                PowerArg::Sleep => PowerAction::Sleep,
                PowerArg::DisplayOff => PowerAction::DisplayOff,
                PowerArg::Lock => PowerAction::Lock,
                PowerArg::Reboot => PowerAction::Reboot,
            };
            send(
                ws,
                &ClientMsg::Power {
                    action,
                    id: Some(id),
                },
            )
            .await?;
            match await_ack(ws, id).await {
                Ok(()) => {}
                Err(err) => {
                    // Sleep/shutdown may tear the network down before the ack.
                    println!("command sent (connection ended: {err})");
                }
            }
        }
        Command::MouseMove { dx, dy } => {
            send(ws, &ClientMsg::MouseMove { dx: *dx, dy: *dy }).await?;
            sync(ws, id).await?;
        }
        Command::Click { btn } => {
            let btn = match btn {
                ButtonArg::Left => Button::Left,
                ButtonArg::Right => Button::Right,
                ButtonArg::Middle => Button::Middle,
            };
            send(
                ws,
                &ClientMsg::MouseButton {
                    btn,
                    act: Action::Click,
                },
            )
            .await?;
            sync(ws, id).await?;
        }
        Command::Watch => {
            send(ws, &ClientMsg::GetState { id: Some(id) }).await?;
            loop {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => break,
                    incoming = recv(ws, Duration::from_secs(30)) => {
                        match incoming {
                            Ok(msg) => print_message(&msg),
                            Err(err) => {
                                eprintln!("watch stopped: {err}");
                                break;
                            }
                        }
                    }
                }
            }
        }
        Command::Clipboard => {
            send(ws, &ClientMsg::ClipboardGet { id: Some(id) }).await?;
            loop {
                match recv(ws, ACK_TIMEOUT).await? {
                    ServerMsg::Clipboard { text } => println!("{text}"),
                    ServerMsg::Ack { id: ack_id } if ack_id == id => break,
                    ServerMsg::Error {
                        code,
                        msg,
                        id: Some(err_id),
                    } if err_id == id => bail!("{code}: {msg}"),
                    other => print_message(&other),
                }
            }
        }
        Command::ClipboardSet { text } => {
            send(
                ws,
                &ClientMsg::ClipboardSet {
                    text: text.clone(),
                    id: Some(id),
                },
            )
            .await?;
            await_ack(ws, id).await?;
        }
        Command::Media { key } => {
            let key = match key {
                MediaArg::PlayPause => MediaKey::PlayPause,
                MediaArg::Next => MediaKey::Next,
                MediaArg::Prev => MediaKey::Prev,
                MediaArg::Stop => MediaKey::Stop,
            };
            send(ws, &ClientMsg::MediaKey { key, id: Some(id) }).await?;
            await_ack(ws, id).await?;
        }
        Command::Awake { state } => {
            send(
                ws,
                &ClientMsg::KeepAwake {
                    on: matches!(state, OnOff::On),
                    id: Some(id),
                },
            )
            .await?;
            await_ack(ws, id).await?;
        }
        Command::Pair { .. } => {}
    }
    Ok(())
}

/// Fire-and-forget commands are followed by `get_state` to guarantee the
/// server has processed them before the client exits.
async fn sync(ws: &mut Ws, id: u32) -> anyhow::Result<()> {
    send(ws, &ClientMsg::GetState { id: Some(id) }).await?;
    await_ack(ws, id).await?;
    println!("sent");
    Ok(())
}

async fn await_ack(ws: &mut Ws, id: u32) -> anyhow::Result<()> {
    loop {
        match recv(ws, ACK_TIMEOUT).await? {
            ServerMsg::Ack { id: ack_id } if ack_id == id => {
                println!("ack id={id}");
                return Ok(());
            }
            ServerMsg::Error {
                code,
                msg,
                id: Some(err_id),
            } if err_id == id => {
                bail!("{code}: {msg}");
            }
            ServerMsg::Error { code, msg, id } => {
                println!("error code={code} msg={msg} id={id:?}");
            }
            other => print_message(&other),
        }
    }
}

fn print_message(msg: &ServerMsg) {
    match msg {
        ServerMsg::State { volume, muted } => println!("state volume={volume} muted={muted}"),
        ServerMsg::Error { code, msg, id } => {
            println!("error code={} msg={msg} id={id:?}", code.as_str())
        }
        ServerMsg::Ack { id } => println!("ack id={id}"),
        ServerMsg::Welcome {
            ver,
            server_name,
            os,
        } => println!("welcome ver={ver} server={server_name} os={os}"),
        ServerMsg::Paired { .. } => println!("paired"),
        ServerMsg::Clipboard { text } => println!("clipboard {text:?}"),
        ServerMsg::FileSaved { name, path } => println!("file saved name={name} path={path}"),
        ServerMsg::FileSendBegin { name, size } => {
            println!("file send begin name={name} size={size}")
        }
        ServerMsg::FileSendChunk { data } => println!("file send chunk {}", data.len()),
        ServerMsg::FileSendEnd { name } => println!("file send end name={name}"),
    }
}

async fn send(ws: &mut Ws, msg: &ClientMsg) -> anyhow::Result<()> {
    let text = serde_json::to_string(msg).expect("protocol message serialization");
    ws.send(Message::Text(text.into())).await?;
    Ok(())
}

async fn recv(ws: &mut Ws, wait: Duration) -> anyhow::Result<ServerMsg> {
    timeout(wait, async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Text(text))) => {
                    return serde_json::from_str::<ServerMsg>(text.as_str())
                        .with_context(|| format!("invalid server message: {text}"));
                }
                Some(Ok(Message::Close(frame))) => {
                    bail!("server closed the connection: {frame:?}");
                }
                Some(Ok(_)) => continue,
                Some(Err(err)) => return Err(err).context("websocket error"),
                None => bail!("connection closed"),
            }
        }
    })
    .await
    .context("timed out waiting for the server")?
}

fn load_stored(path: &Path) -> Stored {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save_stored(path: &Path, stored: &Stored) -> anyhow::Result<()> {
    let text = serde_json::to_string_pretty(stored)?;
    std::fs::write(path, text).with_context(|| format!("failed to write {}", path.display()))?;
    Ok(())
}
