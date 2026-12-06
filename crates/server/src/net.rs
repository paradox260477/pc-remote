//! TCP listener, optional TLS handshake and connection accounting.

use crate::session;
use crate::state::ServerState;
use crate::tls::TlsIdentity;
use anyhow::Context;
use futures_util::SinkExt;
use protocol::{CLOSE_OVERLOADED, MAX_SESSIONS};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tokio::time::timeout;
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::Message;

/// TLS handshakes must not hold a connection forever.
const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Binds the configured address, wraps connections in TLS and serves.
pub async fn run(state: Arc<ServerState>, tls: TlsIdentity) -> anyhow::Result<()> {
    let addr = SocketAddr::new(state.config.bind, state.config.port);
    let listener = TcpListener::bind(addr)
        .await
        .with_context(|| format!("failed to bind {addr}"))?;
    tracing::info!(
        %addr,
        fingerprint = %tls.fingerprint,
        "listening for WSS connections"
    );
    serve_inner(listener, state, Some(tls.acceptor)).await
}

/// Serves plain WebSocket on an already-bound listener (used by tests).
pub async fn serve(listener: TcpListener, state: Arc<ServerState>) -> anyhow::Result<()> {
    serve_inner(listener, state, None).await
}

/// Serves TLS WebSocket on an already-bound listener (used by tests).
pub async fn serve_tls(
    listener: TcpListener,
    state: Arc<ServerState>,
    tls: TlsIdentity,
) -> anyhow::Result<()> {
    serve_inner(listener, state, Some(tls.acceptor)).await
}

async fn serve_inner(
    listener: TcpListener,
    state: Arc<ServerState>,
    acceptor: Option<TlsAcceptor>,
) -> anyhow::Result<()> {
    // Slots are taken only by connections that completed the TLS handshake.
    // Charging them earlier let a few idle or slow TCP connections fill every
    // slot for the whole handshake timeout and lock out a real client with
    // `4503 too many sessions`.
    let sessions = Arc::new(Semaphore::new(MAX_SESSIONS));

    loop {
        let (stream, peer) = listener.accept().await?;
        let _ = stream.set_nodelay(true);
        let state = Arc::clone(&state);
        let sessions = Arc::clone(&sessions);
        let acceptor = acceptor.clone();

        tokio::spawn(async move {
            match acceptor {
                Some(acceptor) => {
                    let stream = match timeout(TLS_HANDSHAKE_TIMEOUT, acceptor.accept(stream)).await
                    {
                        Ok(Ok(tls)) => tls,
                        Ok(Err(err)) => {
                            tracing::debug!(%peer, %err, "TLS handshake failed");
                            return;
                        }
                        Err(_) => {
                            tracing::debug!(%peer, "TLS handshake timed out");
                            return;
                        }
                    };
                    serve_session(stream, peer, state, sessions).await;
                }
                None => serve_session(stream, peer, state, sessions).await,
            }
        });
    }
}

/// Serves one handshake-complete connection under the session limit.
///
/// The permit lives until the session ends, so a slot is free again as soon
/// as the socket closes; a connection refused here got no slot at all.
async fn serve_session<S>(
    stream: S,
    peer: SocketAddr,
    state: Arc<ServerState>,
    sessions: Arc<Semaphore>,
) where
    S: session::Transport + 'static,
{
    let Ok(_permit) = sessions.try_acquire_owned() else {
        tracing::warn!(%peer, "rejecting connection: session limit reached");
        reject_ws(stream).await;
        return;
    };
    if let Err(err) = session::handle(stream, peer, state).await {
        tracing::debug!(%peer, %err, "connection ended with error");
    }
}

async fn reject_ws<S>(stream: S)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
        return;
    };
    let frame = CloseFrame {
        code: CloseCode::from(CLOSE_OVERLOADED),
        reason: "too many sessions".into(),
    };
    let _ = ws.send(Message::Close(Some(frame))).await;
}
