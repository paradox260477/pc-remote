//! TCP listener, optional TLS handshake and connection accounting.

use crate::session;
use crate::state::ServerState;
use crate::tls::TlsIdentity;
use anyhow::Context;
use futures_util::SinkExt;
use protocol::{CLOSE_OVERLOADED, MAX_SESSIONS};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::Message;

/// TLS handshakes must not hold a session slot indefinitely.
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

async fn serve_inner(
    listener: TcpListener,
    state: Arc<ServerState>,
    acceptor: Option<TlsAcceptor>,
) -> anyhow::Result<()> {
    let sessions = Arc::new(AtomicUsize::new(0));

    loop {
        let (stream, peer) = listener.accept().await?;
        let _ = stream.set_nodelay(true);
        let state = Arc::clone(&state);
        let sessions = Arc::clone(&sessions);
        let acceptor = acceptor.clone();
        let active = sessions.fetch_add(1, Ordering::SeqCst);

        tokio::spawn(async move {
            let _guard = SessionGuard {
                count: Arc::clone(&sessions),
            };
            if active >= MAX_SESSIONS {
                tracing::warn!(%peer, "rejecting connection: session limit reached");
                reject_overloaded(stream, acceptor).await;
                return;
            }

            if let Some(acceptor) = acceptor {
                match timeout(TLS_HANDSHAKE_TIMEOUT, acceptor.accept(stream)).await {
                    Ok(Ok(tls)) => {
                        if let Err(err) = session::handle(tls, peer, state).await {
                            tracing::debug!(%peer, %err, "connection ended with error");
                        }
                    }
                    Ok(Err(err)) => tracing::debug!(%peer, %err, "TLS handshake failed"),
                    Err(_) => tracing::debug!(%peer, "TLS handshake timed out"),
                }
            } else if let Err(err) = session::handle(stream, peer, state).await {
                tracing::debug!(%peer, %err, "connection ended with error");
            }
        });
    }
}

struct SessionGuard {
    count: Arc<AtomicUsize>,
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        self.count.fetch_sub(1, Ordering::SeqCst);
    }
}

async fn reject_overloaded(stream: TcpStream, acceptor: Option<TlsAcceptor>) {
    match acceptor {
        Some(acceptor) => {
            if let Ok(Ok(tls)) = timeout(TLS_HANDSHAKE_TIMEOUT, acceptor.accept(stream)).await {
                reject_ws(tls).await;
            }
        }
        None => reject_ws(stream).await,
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
