//! Session limit accounting over TLS.
//!
//! A session slot must be taken only by a connection that completed the TLS
//! handshake: idle TCP connections used to fill every slot for the whole
//! handshake timeout and lock a real client out with `4503 too many sessions`.

use futures_util::{SinkExt, StreamExt};
use pc_remote_server::config::Config;
use pc_remote_server::tls::TlsIdentity;
use pc_remote_server::{net, state::ServerState};
use platform::mock::MockPlatform;
use platform::{Platform, PlatformHandle};
use protocol::{ClientMsg, ServerMsg, CLOSE_OVERLOADED, MAX_SESSIONS, PROTOCOL_VERSION};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{sleep, timeout};
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

type Ws = WebSocketStream<tokio_rustls::client::TlsStream<TcpStream>>;

struct Fixture {
    addr: SocketAddr,
    token: String,
    device_id: String,
    data_dir: PathBuf,
}

async fn start() -> Fixture {
    let mock: Arc<dyn Platform> = Arc::new(MockPlatform::new());
    let data_dir = temp_dir();
    let state = ServerState::new(
        PlatformHandle::spawn(mock),
        Config::new("test-pc", data_dir.clone()),
    )
    .expect("state");

    let device_id = "test-device".to_owned();
    let token = state
        .auth
        .pair_device(&device_id, "Pixel")
        .expect("pair device");

    let tls = TlsIdentity::load_or_create(&data_dir, "test-pc").expect("tls");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = Arc::clone(&state);
    tokio::spawn(async move {
        let _ = net::serve_tls(listener, served, tls).await;
    });

    Fixture {
        addr,
        token,
        device_id,
        data_dir,
    }
}

fn temp_dir() -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("pc-remote-limit-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Test-only verifier: the client pins the fingerprint in production, while
/// this test only needs the TLS layer to negotiate.
#[derive(Debug)]
struct TrustAnyCert;

impl ServerCertVerifier for TrustAnyCert {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &provider().signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// `ring` is the provider the server builds against; the post-quantum default
/// would need a C toolchain this project does not use (see `tls::init_crypto`).
#[allow(deprecated)]
fn provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

fn client_config() -> Arc<rustls::ClientConfig> {
    let _ = provider().install_default();
    Arc::new(
        rustls::ClientConfig::builder()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(TrustAnyCert))
            .with_no_client_auth(),
    )
}

/// Opens a real WSS connection and completes `hello`.
async fn connect(fixture: &Fixture) -> Ws {
    let tcp = timeout(Duration::from_secs(5), TcpStream::connect(fixture.addr))
        .await
        .expect("connect timed out")
        .expect("connect");
    let connector = TlsConnector::from(client_config());
    let name = ServerName::try_from("127.0.0.1").unwrap().to_owned();
    let tls = timeout(Duration::from_secs(5), connector.connect(name, tcp))
        .await
        .expect("TLS handshake timed out")
        .expect("TLS handshake");

    let (mut ws, _) = timeout(
        Duration::from_secs(5),
        tokio_tungstenite::client_async(format!("wss://127.0.0.1:{}/ws", fixture.addr.port()), tls),
    )
    .await
    .expect("websocket handshake timed out")
    .expect("websocket handshake");

    let hello = ClientMsg::Hello {
        ver: PROTOCOL_VERSION,
        device_id: fixture.device_id.clone(),
        token: fixture.token.clone(),
    };
    ws.send(Message::Text(serde_json::to_string(&hello).unwrap().into()))
        .await
        .unwrap();
    ws
}

async fn recv(ws: &mut Ws) -> ServerMsg {
    timeout(Duration::from_secs(5), async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Text(text))) => {
                    return serde_json::from_str(text.as_str()).expect("valid server message")
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                Some(Ok(other)) => panic!("unexpected message: {other:?}"),
                Some(Err(err)) => panic!("websocket error: {err}"),
                None => panic!("connection closed while waiting for a message"),
            }
        }
    })
    .await
    .expect("timed out waiting for a server message")
}

/// A connection that never sends a ClientHello keeps the server in its TLS
/// handshake for the whole timeout. Such connections must not take slots.
#[tokio::test]
async fn slow_tls_handshakes_do_not_take_session_slots() {
    let fixture = start().await;

    let mut idle = Vec::new();
    for _ in 0..MAX_SESSIONS {
        let stream = TcpStream::connect(fixture.addr)
            .await
            .expect("idle connect");
        idle.push(stream);
    }
    // Give the server time to accept them and start their handshakes.
    sleep(Duration::from_millis(300)).await;

    let mut ws = connect(&fixture).await;
    match recv(&mut ws).await {
        ServerMsg::Welcome { ver, .. } => assert_eq!(ver, PROTOCOL_VERSION),
        other => panic!("a real client must not be rejected, got {other:?}"),
    }
    match recv(&mut ws).await {
        ServerMsg::State { .. } => {}
        other => panic!("expected the initial state, got {other:?}"),
    }

    drop(idle);
    let _ = std::fs::remove_dir_all(&fixture.data_dir);
}

/// A client that completes TLS but never sends the WebSocket upgrade must not
/// take a session slot: four such sockets used to lock every real client out
/// with `4503 too many sessions` forever.
#[tokio::test]
async fn stalled_websocket_upgrades_do_not_take_session_slots() {
    let fixture = start().await;

    let mut stalled = Vec::new();
    for _ in 0..MAX_SESSIONS {
        let tcp = TcpStream::connect(fixture.addr).await.expect("connect");
        let connector = TlsConnector::from(client_config());
        let name = ServerName::try_from("127.0.0.1").unwrap().to_owned();
        let tls = timeout(Duration::from_secs(5), connector.connect(name, tcp))
            .await
            .expect("TLS handshake timed out")
            .expect("TLS handshake");
        stalled.push(tls);
    }
    sleep(Duration::from_millis(300)).await;

    let mut ws = connect(&fixture).await;
    match recv(&mut ws).await {
        ServerMsg::Welcome { ver, .. } => assert_eq!(ver, PROTOCOL_VERSION),
        other => panic!("a real client must not be rejected, got {other:?}"),
    }
    match recv(&mut ws).await {
        ServerMsg::State { .. } => {}
        other => panic!("expected the initial state, got {other:?}"),
    }

    drop(stalled);
    let _ = std::fs::remove_dir_all(&fixture.data_dir);
}

/// The limit still applies to established sessions.
#[tokio::test]
async fn the_session_limit_still_rejects_one_client_too_many() {
    let fixture = start().await;

    let mut sessions = Vec::new();
    for _ in 0..MAX_SESSIONS {
        let mut ws = connect(&fixture).await;
        match recv(&mut ws).await {
            ServerMsg::Welcome { .. } => {}
            other => panic!("expected welcome, got {other:?}"),
        }
        recv(&mut ws).await; // initial state
        sessions.push(ws);
    }

    let mut extra = connect(&fixture).await;
    timeout(Duration::from_secs(5), async {
        loop {
            match extra.next().await {
                Some(Ok(Message::Close(Some(frame)))) => {
                    assert_eq!(u16::from(frame.code), CLOSE_OVERLOADED);
                    return;
                }
                Some(Ok(_)) => continue,
                Some(Err(err)) => panic!("websocket error: {err}"),
                None => panic!("connection ended without a close code"),
            }
        }
    })
    .await
    .expect("timed out waiting for the overload close frame");

    drop(sessions);
    let _ = std::fs::remove_dir_all(&fixture.data_dir);
}
