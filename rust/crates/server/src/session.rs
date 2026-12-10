//! One WebSocket connection: handshake, dispatch loop, keepalive, cleanup.

use crate::files::{IncomingFile, OutgoingFile};
use crate::pairing::RedeemOutcome;
use crate::rate_limit::RateLimiter;
use crate::state::{PushJob, PushProgress, ServerState};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{Sink, SinkExt, StreamExt};
use platform::{PlatformError, VolumeState};
use protocol::{
    parse_client_msg, Action, Button, ClientMsg, ErrorCode, PowerAction, ServerMsg,
    ValidationError, AUTH_FAILURE_DELAY, CLOSE_OVERLOADED, CLOSE_RATE_LIMITED, CLOSE_TOO_BIG,
    CLOSE_UNAUTHORIZED, CLOSE_UNSUPPORTED_VERSION, DISPLAY_OFF_MOUSE_IGNORE, FILE_PUSH_CHUNK_BYTES,
    HANDSHAKE_TIMEOUT, MAX_MESSAGE_SIZE, PING_INTERVAL, PONG_TIMEOUT, PROTOCOL_VERSION,
    STATE_DEBOUNCE, WS_HANDSHAKE_TIMEOUT,
};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{sleep, sleep_until, timeout, Instant as TokioInstant};
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{accept_async_with_config, WebSocketStream};

/// Any stream accepted by the session handler: plain TCP or a TLS stream.
pub trait Transport: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Transport for T {}

type BoxedTransport = Box<dyn Transport>;
type Ws = WebSocketStream<BoxedTransport>;
type StreamOf = SplitStream<Ws>;

/// Frames waiting for the task that owns the socket.
const OUTBOX_CAPACITY: usize = 64;

/// Queue between the session loop and the writer task.
///
/// The session reads frames and the writer sends them, so streaming a large
/// file to the phone does not stall pings, pongs or new commands. It also
/// gives the sender a `Sink` the rest of the session already uses.
type SinkOf = Outbox;

struct Outbox {
    tx: tokio::sync::mpsc::Sender<Message>,
}

impl Outbox {
    fn sender(&self) -> tokio::sync::mpsc::Sender<Message> {
        self.tx.clone()
    }

    /// Queues a protocol message. A full queue waits for the writer, so a
    /// large push slows down to the speed of the socket instead of growing
    /// memory, and no frame is ever dropped.
    async fn send_text(&self, msg: &ServerMsg) -> Result<(), WsError> {
        self.tx
            .send(Message::Text(msg.to_json().into()))
            .await
            .map_err(|_| WsError::ConnectionClosed)
    }

    async fn send_state(&self, volume: VolumeState) -> Result<(), WsError> {
        self.send_text(&ServerMsg::State {
            volume: volume.volume,
            muted: volume.muted,
        })
        .await
    }

    async fn ping(&self) -> Result<(), WsError> {
        self.tx
            .send(Message::Ping(Vec::new().into()))
            .await
            .map_err(|_| WsError::ConnectionClosed)
    }

    /// Queues a close frame; the writer closes the socket when the queue ends.
    async fn close(&self, code: u16, reason: &str) {
        let frame = CloseFrame {
            code: CloseCode::from(code),
            reason: reason.into(),
        };
        let _ = self.tx.send(Message::Close(Some(frame))).await;
    }
}

/// Handles one client connection. Errors are connection-local.
///
/// `pending` bounds connections that are still in TLS/WebSocket/`hello`
/// setup; it is released as soon as authentication succeeds or the connection
/// ends. `sessions` is the real session limit and is taken only after a
/// successful `hello`/`pair`, so stalled upgrades cannot lock out clients.
pub async fn handle<S>(
    stream: S,
    peer: SocketAddr,
    state: Arc<ServerState>,
    sessions: Arc<Semaphore>,
    pending: OwnedSemaphorePermit,
) -> anyhow::Result<()>
where
    S: Transport + 'static,
{
    let stream: BoxedTransport = Box::new(stream);

    let ws_config = WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE_SIZE))
        .max_frame_size(Some(MAX_MESSAGE_SIZE));
    let mut ws = match timeout(
        WS_HANDSHAKE_TIMEOUT,
        accept_async_with_config(stream, Some(ws_config)),
    )
    .await
    {
        Ok(Ok(ws)) => ws,
        Ok(Err(err)) => return Err(err.into()),
        Err(_) => {
            tracing::debug!(%peer, "websocket upgrade timed out");
            return Ok(());
        }
    };

    let auth = timeout(HANDSHAKE_TIMEOUT, authenticate(&mut ws, &state, peer)).await;
    let auth = match auth {
        Err(_) => {
            tracing::info!(%peer, "handshake timed out");
            close_with(&mut ws, CLOSE_UNAUTHORIZED, "handshake timeout").await;
            return Ok(());
        }
        Ok(Err(AuthError::Closed)) => return Ok(()),
        Ok(Err(AuthError::Protocol(code))) => {
            close_with(&mut ws, code, "authentication failed").await;
            return Ok(());
        }
        Ok(Ok(auth)) => auth,
    };

    // Only authenticated clients consume a real session slot.
    let Ok(_permit) = sessions.try_acquire_owned() else {
        tracing::warn!(%peer, "rejecting connection: session limit reached");
        close_with(&mut ws, CLOSE_OVERLOADED, "too many sessions").await;
        return Ok(());
    };
    drop(pending);

    send_welcome_state(&mut ws, &state)
        .await
        .map_err(|_| anyhow::anyhow!("connection closed before welcome"))?;
    tracing::info!(%peer, device_id = %auth.device_id, "device authenticated");

    let (sink, stream) = ws.split();
    let session = Session::new(Arc::clone(&state));
    state.session_opened();
    session.run(sink, stream).await;
    state.session_closed();
    tracing::info!(%peer, "session closed");
    Ok(())
}

struct AuthOk {
    device_id: String,
}

enum AuthError {
    Closed,
    Protocol(u16),
}

/// Reads the first `hello`/`pair` and authenticates the connection.
async fn authenticate(
    ws: &mut Ws,
    state: &ServerState,
    peer: SocketAddr,
) -> Result<AuthOk, AuthError> {
    loop {
        let Some(incoming) = ws.next().await else {
            return Err(AuthError::Closed);
        };
        let message = match incoming {
            Ok(message) => message,
            Err(_) => return Err(AuthError::Closed),
        };

        match message {
            Message::Text(text) => {
                let cmd = match parse_client_msg(text.as_str()) {
                    Ok(cmd) => cmd,
                    Err(err) => {
                        let _ = send_msg(
                            ws,
                            &ServerMsg::error(ErrorCode::BadRequest, err.to_string(), None),
                        )
                        .await;
                        continue;
                    }
                };

                if let Err(err) = cmd.validate() {
                    if let ValidationError::UnsupportedVersion(ver) = err {
                        let _ = send_msg(
                            ws,
                            &ServerMsg::error(
                                ErrorCode::UnsupportedVersion,
                                format!("unsupported protocol version: {ver}"),
                                None,
                            ),
                        )
                        .await;
                        return Err(AuthError::Protocol(CLOSE_UNSUPPORTED_VERSION));
                    }
                    let _ = send_msg(
                        ws,
                        &ServerMsg::error(ErrorCode::BadRequest, err.to_string(), None),
                    )
                    .await;
                    continue;
                }

                match cmd {
                    ClientMsg::Hello {
                        token, device_id, ..
                    } => {
                        if !state.auth.verify(&device_id, &token) {
                            return auth_failed(ws, "invalid token").await;
                        }
                        return Ok(AuthOk { device_id });
                    }
                    ClientMsg::Pair {
                        device_id,
                        device_name,
                        code,
                        ..
                    } => {
                        match state.pairing.redeem(&code, peer.ip()) {
                            RedeemOutcome::Accepted => {}
                            RedeemOutcome::Rejected => {
                                tracing::info!(device_id = %device_id, "pairing code rejected");
                                return auth_failed(ws, "invalid or expired pairing code").await;
                            }
                            RedeemOutcome::RateLimited => {
                                tracing::warn!(%peer, "pairing attempts rate limited");
                                let _ = send_msg(
                                    ws,
                                    &ServerMsg::error(
                                        ErrorCode::RateLimited,
                                        "too many pairing attempts; try again later",
                                        None,
                                    ),
                                )
                                .await;
                                return Err(AuthError::Protocol(CLOSE_RATE_LIMITED));
                            }
                        }
                        let token = match state.auth.pair_device(&device_id, &device_name) {
                            Ok(token) => token,
                            Err(err) => {
                                tracing::error!(%err, "failed to store paired device");
                                let _ = send_msg(
                                    ws,
                                    &ServerMsg::error(
                                        ErrorCode::Internal,
                                        "failed to store device",
                                        None,
                                    ),
                                )
                                .await;
                                return Err(AuthError::Protocol(CLOSE_UNAUTHORIZED));
                            }
                        };
                        tracing::info!(device_id = %device_id, device = %device_name, "device paired");
                        send_msg(ws, &ServerMsg::Paired { token })
                            .await
                            .map_err(|_| AuthError::Closed)?;
                        return Ok(AuthOk { device_id });
                    }
                    _ => {
                        return auth_failed(ws, "authentication required").await;
                    }
                }
            }
            Message::Binary(_) => {
                let _ = send_msg(
                    ws,
                    &ServerMsg::error(
                        ErrorCode::BadRequest,
                        "binary frames are not supported",
                        None,
                    ),
                )
                .await;
            }
            Message::Close(_) => return Err(AuthError::Closed),
            Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
        }
    }
}

async fn auth_failed(ws: &mut Ws, reason: &str) -> Result<AuthOk, AuthError> {
    sleep(AUTH_FAILURE_DELAY).await;
    let _ = send_msg(ws, &ServerMsg::error(ErrorCode::Unauthorized, reason, None)).await;
    Err(AuthError::Protocol(CLOSE_UNAUTHORIZED))
}

/// Sends `welcome` followed by the current `state`, as after hello and pair.
async fn send_welcome_state(ws: &mut Ws, state: &ServerState) -> Result<(), AuthError> {
    let welcome = ServerMsg::Welcome {
        ver: PROTOCOL_VERSION,
        server_name: state.config.server_name.clone(),
        os: std::env::consts::OS.to_owned(),
    };
    send_msg(ws, &welcome)
        .await
        .map_err(|_| AuthError::Closed)?;

    let volume = state
        .refresh_volume()
        .await
        .unwrap_or_else(|_| state.cached_volume());
    send_state(ws, volume).await.map_err(|_| AuthError::Closed)
}

struct Session {
    state: Arc<ServerState>,
    limiter: RateLimiter,
    /// Buttons pressed via `down` and not yet released.
    pressed: Vec<Button>,
    ignore_mouse_until: Option<Instant>,
    /// This session holds a keep-awake request that must be dropped on exit.
    keep_awake: bool,
    /// File opened by `file_begin` and not yet finished.
    incoming: Option<IncomingFile>,
    /// Files the tray wants to send. Subscribed at creation, so a push queued
    /// right after "device authenticated" is not lost.
    pushes: Option<broadcast::Receiver<Arc<PushJob>>>,
}

impl Session {
    fn new(state: Arc<ServerState>) -> Self {
        let pushes = state.subscribe_pushes();
        Self {
            state,
            limiter: RateLimiter::new(),
            pressed: Vec::new(),
            ignore_mouse_until: None,
            keep_awake: false,
            incoming: None,
            pushes: Some(pushes),
        }
    }

    async fn run(mut self, socket: SplitSink<Ws, Message>, mut stream: StreamOf) {
        let (tx, mut outbox_rx) = tokio::sync::mpsc::channel::<Message>(OUTBOX_CAPACITY);
        let writer = tokio::spawn(async move {
            let mut socket = socket;
            while let Some(message) = outbox_rx.recv().await {
                if socket.send(message).await.is_err() {
                    break;
                }
            }
            let _ = socket.close().await;
        });
        let mut sink = Outbox { tx };
        // Moved out of the field so the loop owns it; the receiver must be the
        // one created before authentication, or an early push is lost.
        let mut pushes = self.pushes.take().expect("push receiver is present");
        // One worker sends pushed files, one at a time. Two tasks sharing the
        // socket would interleave two files into one broken stream.
        let (job_tx, mut job_rx) = tokio::sync::mpsc::channel::<Arc<PushJob>>(8);
        let push_writer = sink.sender();
        let push_state = Arc::clone(&self.state);
        let push_worker = tokio::spawn(async move {
            while let Some(job) = job_rx.recv().await {
                send_file(push_writer.clone(), job, Arc::clone(&push_state)).await;
            }
        });
        let mut state_rx = self.state.subscribe();
        let mut pending_state: Option<Instant> = None;
        let mut ping = tokio::time::interval(PING_INTERVAL);
        ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut last_pong = Instant::now();

        loop {
            let deadline = pending_state;
            let state_timer = async move {
                match deadline {
                    Some(at) => sleep_until(TokioInstant::from_std(at)).await,
                    None => std::future::pending::<()>().await,
                }
            };

            tokio::select! {
                _ = state_timer => {
                    pending_state = None;
                    let volume = self.state.cached_volume();
                    if sink.send_state(volume).await.is_err() {
                        break;
                    }
                }
                incoming = stream.next() => {
                    let Some(incoming) = incoming else { break };
                    match incoming {
                        Ok(Message::Text(text)) => {
                            let id = parse_id(text.as_str());
                            match self.on_text(text.as_str(), &mut sink, id).await {
                                Control::Continue => {}
                                Control::Close(code) => {
                                    sink.close(code, "protocol error").await;
                                    break;
                                }
                            }
                        }
                        Ok(Message::Pong(_)) => last_pong = Instant::now(),
                        Ok(Message::Close(_)) => break,
                        Ok(Message::Ping(_) | Message::Binary(_) | Message::Frame(_)) => {}
                        Err(WsError::Capacity(_)) => {
                            sink.close(CLOSE_TOO_BIG, "message too big").await;
                            break;
                        }
                        Err(err) => {
                            tracing::debug!(%err, "websocket read error");
                            break;
                        }
                    }
                }
                event = state_rx.recv() => {
                    match event {
                        Ok(volume) => {
                            self.state.set_cached_volume(volume);
                            pending_state = Some(Instant::now() + STATE_DEBOUNCE);
                        }
                        Err(RecvError::Lagged(skipped)) => {
                            tracing::debug!(skipped, "state broadcast lagged");
                            pending_state = Some(Instant::now() + STATE_DEBOUNCE);
                        }
                        Err(RecvError::Closed) => {}
                    }
                }
                job = pushes.recv() => {
                    match job {
                        Ok(job) => {
                            // The worker owns the frames; the read loop keeps going.
                            if job_tx.try_send(job).is_err() {
                                tracing::warn!("file push queue is full; the file was not sent");
                            }
                        }
                        Err(RecvError::Lagged(skipped)) => {
                            tracing::debug!(skipped, "file push broadcast lagged");
                        }
                        Err(RecvError::Closed) => {}
                    }
                }
                _ = ping.tick() => {
                    if last_pong.elapsed() > PONG_TIMEOUT {
                        tracing::info!("closing connection: pong timeout");
                        sink.close(1001, "pong timeout").await;
                        break;
                    }
                    if sink.ping().await.is_err() {
                        break;
                    }
                }
            }
        }

        // Stop the push worker: closing the job queue ends it, and abort stops
        // a worker that is still reading a large file.
        drop(job_tx);
        push_worker.abort();
        let _ = push_worker.await;

        self.cleanup(&mut sink).await;
        // Closing the queue lets the writer flush what is left and close the
        // socket itself.
        drop(sink);
        if timeout(Duration::from_secs(2), writer).await.is_err() {
            tracing::debug!("websocket writer did not stop in time");
        }
    }

    /// Releases buttons left pressed when the connection drops.
    async fn cleanup(&mut self, _sink: &mut SinkOf) {
        for btn in self.pressed.drain(..) {
            if let Err(err) = self.state.platform.mouse_button(btn, Action::Up).await {
                tracing::debug!(%err, "failed to release mouse button");
            }
        }
        // A phone that asked for "keep awake" and then vanished must not leave
        // the PC unable to sleep until the server restarts.
        self.release_keep_awake().await;
        // Dropping an unfinished upload deletes its partial file.
        self.incoming = None;
        // The close frame, when one is needed, is queued by the caller; the
        // writer closes the socket once the queue ends.
    }

    /// Applies a keep-awake request, counting it across all sessions.
    async fn set_keep_awake(&mut self, on: bool) -> Result<(), PlatformError> {
        if on == self.keep_awake {
            return Ok(());
        }
        if on {
            let first = self.state.acquire_keep_awake();
            if first {
                if let Err(err) = self.state.platform.set_keep_awake(true).await {
                    self.state.release_keep_awake();
                    return Err(err);
                }
            }
            self.keep_awake = true;
        } else {
            if self.state.release_keep_awake() {
                if let Err(err) = self.state.platform.set_keep_awake(false).await {
                    // Put the count back so cleanup retries instead of leaving
                    // the PC unable to sleep for the rest of the process.
                    self.state.acquire_keep_awake();
                    return Err(err);
                }
            }
            self.keep_awake = false;
        }
        Ok(())
    }

    /// Drops this session's request, turning the platform flag off if it was
    /// the last one.
    async fn release_keep_awake(&mut self) {
        if !std::mem::take(&mut self.keep_awake) {
            return;
        }
        if self.state.release_keep_awake() {
            if let Err(err) = self.state.platform.set_keep_awake(false).await {
                tracing::warn!(%err, "failed to release keep-awake");
            }
        }
    }

    async fn on_text(&mut self, text: &str, sink: &mut SinkOf, id: Option<u32>) -> Control {
        let cmd = match parse_client_msg(text) {
            Ok(cmd) => cmd,
            Err(err) => {
                self.send_error(sink, ErrorCode::BadRequest, err.to_string(), None)
                    .await;
                return Control::Continue;
            }
        };

        if let Err(err) = cmd.validate() {
            if let ValidationError::UnsupportedVersion(ver) = err {
                self.send_error(
                    sink,
                    ErrorCode::UnsupportedVersion,
                    format!("unsupported protocol version: {ver}"),
                    id,
                )
                .await;
                return Control::Close(CLOSE_UNSUPPORTED_VERSION);
            }
            self.send_error(sink, ErrorCode::BadRequest, err.to_string(), id)
                .await;
            return Control::Continue;
        }

        let mouse = cmd.is_mouse();
        let bulk = cmd.is_bulk();
        let allowed = if mouse {
            self.limiter.allow_mouse()
        } else if bulk {
            self.limiter.allow_bulk()
        } else {
            self.limiter.allow_command()
        };
        if !allowed {
            // High-rate traffic is dropped silently; only commands get a reply.
            if !mouse && !bulk {
                self.send_error(sink, ErrorCode::RateLimited, "rate limit exceeded", id)
                    .await;
            }
            return Control::Continue;
        }

        self.dispatch(cmd, sink, id).await
    }

    async fn dispatch(&mut self, cmd: ClientMsg, sink: &mut SinkOf, id: Option<u32>) -> Control {
        match cmd {
            ClientMsg::GetState { .. } => match self.state.refresh_volume().await {
                Ok(volume) => {
                    let _ = sink.send_state(volume).await;
                    if let Some(id) = id {
                        let _ = sink.send_text(&ServerMsg::Ack { id }).await;
                    }
                }
                Err(err) => {
                    self.send_platform_error(sink, err, id).await;
                }
            },
            ClientMsg::VolumeSet { value, .. } => {
                tracing::info!(value, "volume_set");
                match self.state.platform.set_volume(value).await {
                    Ok(()) => self.send_ack(sink, id).await,
                    Err(err) => self.send_platform_error(sink, err, id).await,
                }
            }
            ClientMsg::VolumeMute { on, .. } => {
                tracing::info!(on, "volume_mute");
                match self.state.platform.set_mute(on).await {
                    Ok(()) => self.send_ack(sink, id).await,
                    Err(err) => self.send_platform_error(sink, err, id).await,
                }
            }
            ClientMsg::MouseMove { dx, dy } => {
                if self.mouse_ignored() {
                    return Control::Continue;
                }
                tracing::trace!(dx, dy, "mouse_move");
                if let Err(err) = self
                    .state
                    .platform
                    .mouse_move(i32::from(dx), i32::from(dy))
                    .await
                {
                    tracing::debug!(%err, "mouse move failed");
                }
            }
            ClientMsg::MouseScroll { dx, dy } => {
                if self.mouse_ignored() {
                    return Control::Continue;
                }
                tracing::trace!(dx, dy, "mouse_scroll");
                if let Err(err) = self
                    .state
                    .platform
                    .scroll(i32::from(dx), i32::from(dy))
                    .await
                {
                    tracing::debug!(%err, "scroll failed");
                }
            }
            ClientMsg::MouseButton { btn, act } => {
                tracing::debug!(?btn, ?act, "mouse_button");
                match act {
                    Action::Down => {
                        if !self.pressed.contains(&btn) {
                            self.pressed.push(btn);
                        }
                    }
                    Action::Up => self.pressed.retain(|pressed| *pressed != btn),
                    Action::Click => {}
                }
                if let Err(err) = self.state.platform.mouse_button(btn, act).await {
                    tracing::debug!(%err, "mouse button failed");
                }
            }
            ClientMsg::Power { action, .. } => {
                self.handle_power(action, sink, id).await;
            }
            ClientMsg::ClipboardGet { .. } => match self.state.platform.clipboard_text().await {
                Ok(text) => {
                    // The phone only needs a short snippet; keep the frame small
                    // even when the text is Cyrillic, CJK or emoji.
                    let text = protocol::fit_clipboard(&text);
                    let _ = sink.send_text(&ServerMsg::Clipboard { text }).await;
                    self.send_ack(sink, id).await;
                }
                Err(err) => self.send_platform_error(sink, err, id).await,
            },
            ClientMsg::ClipboardSet { text, .. } => {
                tracing::info!(chars = text.chars().count(), "clipboard_set");
                match self.state.platform.set_clipboard_text(text).await {
                    Ok(()) => self.send_ack(sink, id).await,
                    Err(err) => self.send_platform_error(sink, err, id).await,
                }
            }
            ClientMsg::MediaKey { key, .. } => {
                tracing::info!(?key, "media_key");
                match self.state.platform.media_key(key).await {
                    Ok(()) => self.send_ack(sink, id).await,
                    Err(err) => self.send_platform_error(sink, err, id).await,
                }
            }
            ClientMsg::KeepAwake { on, .. } => {
                tracing::info!(on, "keep_awake");
                match self.set_keep_awake(on).await {
                    Ok(()) => self.send_ack(sink, id).await,
                    Err(err) => self.send_platform_error(sink, err, id).await,
                }
            }
            ClientMsg::KeyboardText { text, .. } => {
                tracing::info!(chars = text.chars().count(), "keyboard_text");
                match self.state.platform.type_text(text).await {
                    Ok(()) => self.send_ack(sink, id).await,
                    Err(err) => self.send_platform_error(sink, err, id).await,
                }
            }
            ClientMsg::KeyboardKey { key, .. } => {
                tracing::info!(?key, "keyboard_key");
                match self.state.platform.press_key(key).await {
                    Ok(()) => self.send_ack(sink, id).await,
                    Err(err) => self.send_platform_error(sink, err, id).await,
                }
            }
            ClientMsg::FileBegin { name, size, .. } => {
                if self.incoming.is_some() {
                    self.send_error(
                        sink,
                        ErrorCode::BadRequest,
                        "another file is still uploading",
                        id,
                    )
                    .await;
                    return Control::Continue;
                }
                let dir = self.state.config.receive_dir.clone();
                match IncomingFile::create(&dir, &name, size) {
                    Ok(file) => {
                        tracing::info!(name = %file.name(), size, "file_begin");
                        self.incoming = Some(file);
                        self.send_ack(sink, id).await;
                    }
                    Err(err) => {
                        tracing::warn!(%err, "file_begin failed");
                        self.send_error(sink, ErrorCode::Internal, err.to_string(), id)
                            .await;
                    }
                }
            }
            ClientMsg::FileChunk { data } => {
                if self.incoming.is_none() {
                    tracing::debug!("file_chunk without file_begin");
                    return Control::Continue;
                }
                let decoded = match STANDARD.decode(data.as_bytes()) {
                    Ok(bytes) => bytes,
                    Err(err) => {
                        tracing::warn!(%err, "file chunk is not valid base64");
                        self.incoming = None;
                        self.send_error(
                            sink,
                            ErrorCode::BadRequest,
                            "file chunk is not valid base64",
                            None,
                        )
                        .await;
                        return Control::Continue;
                    }
                };
                let result = self
                    .incoming
                    .as_mut()
                    .expect("upload checked above")
                    .write_chunk(&decoded);
                if let Err(err) = result {
                    tracing::warn!(%err, "file chunk rejected");
                    self.incoming = None;
                    self.send_error(sink, ErrorCode::BadRequest, err.to_string(), None)
                        .await;
                }
            }
            ClientMsg::FileEnd { .. } => {
                let Some(file) = self.incoming.take() else {
                    self.send_error(sink, ErrorCode::BadRequest, "no file is uploading", id)
                        .await;
                    return Control::Continue;
                };
                match file.finish() {
                    Ok((name, path)) => {
                        // The tray offers to open the file that just arrived.
                        self.state.notify_file_saved(&path);
                        let path = path.display().to_string();
                        tracing::info!(%name, %path, "file saved");
                        let _ = sink.send_text(&ServerMsg::FileSaved { name, path }).await;
                        self.send_ack(sink, id).await;
                    }
                    Err(err) => {
                        tracing::warn!(%err, "file_end failed");
                        self.send_error(sink, ErrorCode::Internal, err.to_string(), id)
                            .await;
                    }
                }
            }
            ClientMsg::Hello { .. } | ClientMsg::Pair { .. } => {
                self.send_error(sink, ErrorCode::BadRequest, "already authenticated", id)
                    .await;
            }
        }

        Control::Continue
    }

    async fn handle_power(&mut self, action: PowerAction, sink: &mut SinkOf, id: Option<u32>) {
        tracing::info!(?action, "power");
        match action {
            PowerAction::DisplayOff => {
                self.ignore_mouse_until = Some(Instant::now() + DISPLAY_OFF_MOUSE_IGNORE);
                match self.state.platform.display_off().await {
                    Ok(()) => self.send_ack(sink, id).await,
                    Err(err) => self.send_platform_error(sink, err, id).await,
                }
            }
            // Ack first so it reaches the phone before the machine goes down.
            PowerAction::Sleep => {
                self.send_ack(sink, id).await;
                sleep(Duration::from_millis(300)).await;
                if let Err(err) = self.state.platform.sleep().await {
                    self.send_platform_error(sink, err, None).await;
                }
            }
            PowerAction::Shutdown => {
                self.send_ack(sink, id).await;
                if let Err(err) = self.state.platform.shutdown().await {
                    self.send_platform_error(sink, err, None).await;
                }
            }
            // Locking keeps the session and the network, so the phone stays
            // connected and can unlock nothing but the PC's own login screen.
            PowerAction::Lock => match self.state.platform.lock().await {
                Ok(()) => self.send_ack(sink, id).await,
                Err(err) => self.send_platform_error(sink, err, id).await,
            },
            PowerAction::Reboot => {
                self.send_ack(sink, id).await;
                sleep(Duration::from_millis(300)).await;
                if let Err(err) = self.state.platform.reboot().await {
                    self.send_platform_error(sink, err, None).await;
                }
            }
        }
    }

    fn mouse_ignored(&self) -> bool {
        self.ignore_mouse_until
            .is_some_and(|until| Instant::now() < until)
    }

    async fn send_ack(&self, sink: &mut SinkOf, id: Option<u32>) {
        if let Some(id) = id {
            let _ = sink.send_text(&ServerMsg::Ack { id }).await;
        }
    }

    async fn send_error(
        &self,
        sink: &mut SinkOf,
        code: ErrorCode,
        msg: impl Into<String>,
        id: Option<u32>,
    ) {
        let _ = sink.send_text(&ServerMsg::error(code, msg, id)).await;
    }

    async fn send_platform_error(&self, sink: &mut SinkOf, err: PlatformError, id: Option<u32>) {
        let code = match err {
            PlatformError::NotSupported(_) => ErrorCode::NotSupported,
            PlatformError::Failed(_) => ErrorCode::PlatformError,
        };
        tracing::warn!(%err, "platform command failed");
        self.send_error(sink, code, err.to_string(), id).await;
    }
}

/// Streams one file to the phone. Frames go through the session writer, so the
/// read loop keeps answering pings during a large transfer.
async fn send_file(
    tx: tokio::sync::mpsc::Sender<Message>,
    job: Arc<PushJob>,
    state: Arc<ServerState>,
) {
    let progress = |sent: u64, total: u64| PushProgress {
        id: job.id,
        name: job.name.clone(),
        sent,
        total,
    };

    // Open the file before `file_send_begin`: a phone that gets a begin and no
    // end would keep a half file forever. The opened size is the truth, so a
    // file that changed after the tray checked it is still sent correctly.
    let mut file = match OutgoingFile::open(&job.path) {
        Ok(file) => file,
        Err(err) => {
            tracing::warn!(%err, name = %job.name, "cannot open the file to send");
            return;
        }
    };
    let total = file.size();
    state.report_push_progress(progress(0, total));

    let begin = ServerMsg::FileSendBegin {
        name: job.name.clone(),
        size: total,
    };
    if tx
        .send(Message::Text(begin.to_json().into()))
        .await
        .is_err()
    {
        return;
    }

    let mut buffer = vec![0u8; FILE_PUSH_CHUNK_BYTES];
    let mut sent = 0u64;
    while sent < total {
        let read = match file.read_chunk(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read.min((total - sent) as usize),
            Err(err) => {
                tracing::warn!(%err, "reading the file to send failed");
                break;
            }
        };
        if read == 0 {
            break;
        }
        sent += read as u64;
        let chunk = ServerMsg::FileSendChunk {
            data: STANDARD.encode(&buffer[..read]),
        };
        if tx
            .send(Message::Text(chunk.to_json().into()))
            .await
            .is_err()
        {
            return;
        }
        state.report_push_progress(progress(sent, total));
    }

    // The end frame always goes out: the phone then discards a short file
    // instead of waiting for a transfer that will never finish.
    let end = ServerMsg::FileSendEnd {
        name: job.name.clone(),
    };
    let _ = tx.send(Message::Text(end.to_json().into())).await;
    if sent == total {
        tracing::info!(name = %job.name, bytes = sent, "file sent to the phone");
    } else {
        tracing::warn!(
            name = %job.name,
            bytes = sent,
            expected = total,
            "file push ended early"
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Control {
    Continue,
    Close(u16),
}

fn parse_id(text: &str) -> Option<u32> {
    #[derive(serde::Deserialize)]
    struct IdOnly {
        #[serde(default)]
        id: Option<u32>,
    }
    serde_json::from_str::<IdOnly>(text).ok().and_then(|m| m.id)
}

async fn send_msg<S>(sink: &mut S, msg: &ServerMsg) -> Result<(), WsError>
where
    S: Sink<Message, Error = WsError> + Unpin,
{
    sink.send(Message::Text(msg.to_json().into())).await
}

async fn send_state<S>(sink: &mut S, volume: VolumeState) -> Result<(), WsError>
where
    S: Sink<Message, Error = WsError> + Unpin,
{
    let msg = ServerMsg::State {
        volume: volume.volume,
        muted: volume.muted,
    };
    send_msg(sink, &msg).await
}

async fn close_with<S>(sink: &mut S, code: u16, reason: &str)
where
    S: Sink<Message, Error = WsError> + Unpin,
{
    let frame = CloseFrame {
        code: CloseCode::from(code),
        reason: reason.into(),
    };
    let _ = sink.send(Message::Close(Some(frame))).await;
}
