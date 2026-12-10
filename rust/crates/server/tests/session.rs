//! End-to-end session tests: a real TCP/WebSocket server on localhost, the
//! mock platform, and a tungstenite client.

use base64::{engine::general_purpose::STANDARD, Engine as _};
use futures_util::{SinkExt, StreamExt};
use pc_remote_server::config::Config;
use pc_remote_server::{net, state::ServerState};
use platform::mock::{MockCall, MockPlatform};
use platform::{Platform, PlatformHandle};
use protocol::{
    Action, Button, ClientMsg, ErrorCode, MediaKey, PowerAction, ServerMsg, SpecialKey,
    CLOSE_OVERLOADED, CLOSE_RATE_LIMITED, CLOSE_UNAUTHORIZED, PROTOCOL_VERSION,
};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct Fixture {
    addr: SocketAddr,
    mock: Arc<MockPlatform>,
    state: Arc<ServerState>,
    token: String,
    device_id: String,
    data_dir: PathBuf,
}

async fn start() -> Fixture {
    let mock = Arc::new(MockPlatform::new());
    let backend: Arc<dyn Platform> = mock.clone();
    let data_dir = temp_dir();
    let mut config = Config::new("test-pc", data_dir.clone());
    // Keep test uploads out of the real Downloads folder.
    config.receive_dir = data_dir.join("received");
    let state = ServerState::new(PlatformHandle::spawn(backend), config).expect("state");

    // Pair the device used by most tests so `hello` carries a valid token.
    let device_id = "test-device".to_owned();
    let token = state
        .auth
        .pair_device(&device_id, "Pixel")
        .expect("pair device");

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = Arc::clone(&state);
    tokio::spawn(async move {
        let _ = net::serve(listener, served).await;
    });

    Fixture {
        addr,
        mock,
        state,
        token,
        device_id,
        data_dir,
    }
}

fn temp_dir() -> PathBuf {
    // A counter, not the clock: Windows' coarse timer repeats across the
    // parallel tests, which then shared one devices.json and failed each other.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("pc-remote-session-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn connect(fixture: &Fixture) -> Ws {
    let url = format!("ws://{}/ws", fixture.addr);
    let (ws, _) = connect_async(url).await.expect("connect");
    ws
}

async fn send(ws: &mut Ws, msg: &ClientMsg) {
    let text = serde_json::to_string(msg).unwrap();
    ws.send(Message::Text(text.into())).await.unwrap();
}

async fn send_raw(ws: &mut Ws, text: &str) {
    ws.send(Message::Text(text.to_owned().into()))
        .await
        .unwrap();
}

async fn recv(ws: &mut Ws) -> ServerMsg {
    timeout(Duration::from_secs(2), async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Text(text))) => {
                    return serde_json::from_str(text.as_str()).expect("valid server message");
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                Some(Ok(other)) => panic!("unexpected websocket message: {other:?}"),
                Some(Err(err)) => panic!("websocket error: {err}"),
                None => panic!("connection closed while waiting for a message"),
            }
        }
    })
    .await
    .expect("timed out waiting for server message")
}

async fn hello(ws: &mut Ws, fixture: &Fixture) {
    send(
        ws,
        &ClientMsg::Hello {
            ver: PROTOCOL_VERSION,
            device_id: fixture.device_id.clone(),
            token: fixture.token.clone(),
        },
    )
    .await;

    match recv(ws).await {
        ServerMsg::Welcome {
            ver, server_name, ..
        } => {
            assert_eq!(ver, PROTOCOL_VERSION);
            assert_eq!(server_name, "test-pc");
        }
        other => panic!("expected welcome, got {other:?}"),
    }
    match recv(ws).await {
        ServerMsg::State { .. } => {}
        other => panic!("expected initial state, got {other:?}"),
    }
}

/// Consumes the `welcome` and initial `state` sent after pair/hello.
async fn expect_welcome_and_state(ws: &mut Ws) {
    match recv(ws).await {
        ServerMsg::Welcome { .. } => {}
        other => panic!("expected welcome, got {other:?}"),
    }
    match recv(ws).await {
        ServerMsg::State { .. } => {}
        other => panic!("expected initial state, got {other:?}"),
    }
}

async fn expect_close_code(ws: &mut Ws, expected: u16) {
    timeout(Duration::from_secs(2), async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Close(Some(frame)))) => {
                    assert_eq!(u16::from(frame.code), expected);
                    return;
                }
                Some(Ok(Message::Close(None))) => panic!("close frame without code"),
                Some(Ok(Message::Text(text))) => {
                    // The server may send a final error before closing.
                    let msg: ServerMsg = serde_json::from_str(text.as_str()).unwrap();
                    assert!(
                        matches!(msg, ServerMsg::Error { .. }),
                        "expected error, got {msg:?}"
                    );
                }
                Some(Ok(_)) => continue,
                Some(Err(_)) | None => panic!("connection ended without a close code"),
            }
        }
    })
    .await
    .expect("timed out waiting for close frame");
}

async fn wait_for_call(mock: &MockPlatform, needle: MockCall) {
    for _ in 0..300 {
        if mock.calls().contains(&needle) {
            return;
        }
        sleep(Duration::from_millis(10)).await;
    }
    panic!(
        "platform call {needle:?} was not recorded; got {:?}",
        mock.calls()
    );
}

#[tokio::test]
async fn hello_accepts_valid_token() {
    let fixture = start().await;
    let mut ws = connect(&fixture).await;
    hello(&mut ws, &fixture).await;
}

#[tokio::test]
async fn hello_rejects_invalid_token_and_closes_4401() {
    let fixture = start().await;
    let mut ws = connect(&fixture).await;

    send(
        &mut ws,
        &ClientMsg::Hello {
            ver: PROTOCOL_VERSION,
            device_id: "test-device".into(),
            token: "wrong".into(),
        },
    )
    .await;

    match recv(&mut ws).await {
        ServerMsg::Error { code, .. } => assert_eq!(code, ErrorCode::Unauthorized),
        other => panic!("expected unauthorized, got {other:?}"),
    }
    expect_close_code(&mut ws, CLOSE_UNAUTHORIZED).await;
}

#[tokio::test]
async fn pair_redeems_a_one_time_code_and_issues_a_token() {
    let fixture = start().await;
    let mut ws = connect(&fixture).await;

    let code = fixture.state.pairing.open();
    send(
        &mut ws,
        &ClientMsg::Pair {
            ver: PROTOCOL_VERSION,
            device_id: "fresh-device".into(),
            device_name: "Pixel 9".into(),
            code,
        },
    )
    .await;

    let token = match recv(&mut ws).await {
        ServerMsg::Paired { token } => token,
        other => panic!("expected paired, got {other:?}"),
    };
    expect_welcome_and_state(&mut ws).await;

    assert!(fixture.state.auth.verify("fresh-device", &token));
    assert!(!fixture.state.pairing.is_open(), "code must be consumed");
    let _ = std::fs::remove_dir_all(&fixture.data_dir);
}

#[tokio::test]
async fn pair_with_unknown_code_is_unauthorized() {
    let fixture = start().await;
    let mut ws = connect(&fixture).await;
    fixture.state.pairing.open();

    send(
        &mut ws,
        &ClientMsg::Pair {
            ver: PROTOCOL_VERSION,
            device_id: "fresh-device".into(),
            device_name: "Pixel".into(),
            code: "not-the-code".into(),
        },
    )
    .await;

    match recv(&mut ws).await {
        ServerMsg::Error { code, .. } => assert_eq!(code, ErrorCode::Unauthorized),
        other => panic!("expected unauthorized, got {other:?}"),
    }
    expect_close_code(&mut ws, CLOSE_UNAUTHORIZED).await;
    let _ = std::fs::remove_dir_all(&fixture.data_dir);
}

#[tokio::test]
async fn pairing_is_rate_limited_per_address() {
    let fixture = start().await;
    let code = fixture.state.pairing.open();

    for _ in 0..3 {
        let mut ws = connect(&fixture).await;
        send(
            &mut ws,
            &ClientMsg::Pair {
                ver: PROTOCOL_VERSION,
                device_id: "fresh-device".into(),
                device_name: "Pixel".into(),
                code: "00000000".into(),
            },
        )
        .await;
        match recv(&mut ws).await {
            ServerMsg::Error { code, .. } => assert_eq!(code, ErrorCode::Unauthorized),
            other => panic!("expected unauthorized, got {other:?}"),
        }
        expect_close_code(&mut ws, CLOSE_UNAUTHORIZED).await;
    }

    // Even the right code is refused while this address is blocked.
    let mut blocked = connect(&fixture).await;
    send(
        &mut blocked,
        &ClientMsg::Pair {
            ver: PROTOCOL_VERSION,
            device_id: "fresh-device".into(),
            device_name: "Pixel".into(),
            code,
        },
    )
    .await;
    match recv(&mut blocked).await {
        ServerMsg::Error { code, .. } => assert_eq!(code, ErrorCode::RateLimited),
        other => panic!("expected rate_limited, got {other:?}"),
    }
    expect_close_code(&mut blocked, CLOSE_RATE_LIMITED).await;
    assert!(
        fixture.state.pairing.is_open(),
        "block must not consume the code"
    );
    let _ = std::fs::remove_dir_all(&fixture.data_dir);
}

#[tokio::test]
async fn volume_set_updates_mock_and_broadcasts_state() {
    let fixture = start().await;
    let mut ws = connect(&fixture).await;
    hello(&mut ws, &fixture).await;

    send(
        &mut ws,
        &ClientMsg::VolumeSet {
            value: 55,
            id: Some(12),
        },
    )
    .await;

    let mut acked = false;
    loop {
        match recv(&mut ws).await {
            ServerMsg::Ack { id } => {
                assert_eq!(id, 12);
                acked = true;
            }
            ServerMsg::State { volume, muted } => {
                assert_eq!((volume, muted), (55, false));
                break;
            }
            other => panic!("unexpected message: {other:?}"),
        }
    }
    assert!(acked, "volume_set with id must be acked");
    wait_for_call(&fixture.mock, MockCall::SetVolume(55)).await;
    assert_eq!(
        fixture.mock.volume_state(),
        platform::VolumeState {
            volume: 55,
            muted: false
        }
    );
}

#[tokio::test]
async fn mute_toggles_and_reports_state() {
    let fixture = start().await;
    let mut ws = connect(&fixture).await;
    hello(&mut ws, &fixture).await;

    send(
        &mut ws,
        &ClientMsg::VolumeMute {
            on: true,
            id: Some(1),
        },
    )
    .await;

    loop {
        match recv(&mut ws).await {
            ServerMsg::Ack { .. } => {}
            ServerMsg::State { muted, .. } => {
                assert!(muted);
                break;
            }
            other => panic!("unexpected message: {other:?}"),
        }
    }
    wait_for_call(&fixture.mock, MockCall::SetMute(true)).await;
}

#[tokio::test]
async fn out_of_range_volume_is_bad_request_and_connection_stays_open() {
    let fixture = start().await;
    let mut ws = connect(&fixture).await;
    hello(&mut ws, &fixture).await;

    send_raw(&mut ws, r#"{"t":"volume_set","value":150,"id":7}"#).await;
    match recv(&mut ws).await {
        ServerMsg::Error { code, id, .. } => {
            assert_eq!(code, ErrorCode::BadRequest);
            assert_eq!(id, Some(7));
        }
        other => panic!("expected bad_request, got {other:?}"),
    }

    // Connection is still usable.
    send(&mut ws, &ClientMsg::GetState { id: Some(8) }).await;
    loop {
        match recv(&mut ws).await {
            ServerMsg::Ack { id } => {
                assert_eq!(id, 8);
                break;
            }
            ServerMsg::State { .. } => {}
            other => panic!("unexpected message: {other:?}"),
        }
    }
    assert!(
        fixture
            .mock
            .calls()
            .iter()
            .all(|call| !matches!(call, MockCall::SetVolume(_))),
        "invalid volume must not reach the platform"
    );
}

#[tokio::test]
async fn unknown_type_gets_bad_request_without_closing() {
    let fixture = start().await;
    let mut ws = connect(&fixture).await;
    hello(&mut ws, &fixture).await;

    send_raw(&mut ws, r#"{"t":"keyboard_type","text":"hi"}"#).await;
    match recv(&mut ws).await {
        ServerMsg::Error { code, .. } => assert_eq!(code, ErrorCode::BadRequest),
        other => panic!("expected bad_request, got {other:?}"),
    }

    send(&mut ws, &ClientMsg::GetState { id: Some(3) }).await;
    loop {
        match recv(&mut ws).await {
            ServerMsg::Ack { id } => {
                assert_eq!(id, 3);
                break;
            }
            ServerMsg::State { .. } => {}
            other => panic!("unexpected message: {other:?}"),
        }
    }
}

#[tokio::test]
async fn commands_before_auth_are_rejected() {
    let fixture = start().await;
    let mut ws = connect(&fixture).await;

    send(&mut ws, &ClientMsg::GetState { id: Some(1) }).await;
    match recv(&mut ws).await {
        ServerMsg::Error { code, .. } => assert_eq!(code, ErrorCode::Unauthorized),
        other => panic!("expected unauthorized, got {other:?}"),
    }
    expect_close_code(&mut ws, CLOSE_UNAUTHORIZED).await;
}

#[tokio::test]
async fn display_off_ignores_mouse_input() {
    let fixture = start().await;
    let mut ws = connect(&fixture).await;
    hello(&mut ws, &fixture).await;

    send(
        &mut ws,
        &ClientMsg::Power {
            action: PowerAction::DisplayOff,
            id: Some(1),
        },
    )
    .await;
    match recv(&mut ws).await {
        ServerMsg::Ack { id: 1 } => {}
        other => panic!("expected ack, got {other:?}"),
    }
    wait_for_call(&fixture.mock, MockCall::DisplayOff).await;

    send(&mut ws, &ClientMsg::MouseMove { dx: 10, dy: 10 }).await;
    send(&mut ws, &ClientMsg::MouseScroll { dx: 0, dy: 120 }).await;
    send(&mut ws, &ClientMsg::GetState { id: Some(2) }).await;

    loop {
        match recv(&mut ws).await {
            ServerMsg::Ack { id: 2 } => break,
            ServerMsg::State { .. } => {}
            other => panic!("unexpected message: {other:?}"),
        }
    }

    assert!(
        fixture
            .mock
            .calls()
            .iter()
            .all(|call| !matches!(call, MockCall::MouseMove(..) | MockCall::Scroll(..))),
        "mouse input right after display_off must be dropped: {:?}",
        fixture.mock.calls()
    );
}

#[tokio::test]
async fn pressed_button_is_released_when_connection_drops() {
    let fixture = start().await;
    let mut ws = connect(&fixture).await;
    hello(&mut ws, &fixture).await;

    send(
        &mut ws,
        &ClientMsg::MouseButton {
            btn: Button::Left,
            act: Action::Down,
        },
    )
    .await;
    wait_for_call(
        &fixture.mock,
        MockCall::MouseButton(Button::Left, Action::Down),
    )
    .await;

    drop(ws);

    wait_for_call(
        &fixture.mock,
        MockCall::MouseButton(Button::Left, Action::Up),
    )
    .await;
}

#[tokio::test]
async fn fifth_session_is_rejected_with_4503() {
    let fixture = start().await;
    let mut first_four = Vec::new();
    for _ in 0..4 {
        let mut ws = connect(&fixture).await;
        hello(&mut ws, &fixture).await;
        first_four.push(ws);
    }

    let mut fifth = connect(&fixture).await;
    // The server rejects before the handshake; the client observes a close.
    let _ = send(
        &mut fifth,
        &ClientMsg::Hello {
            ver: PROTOCOL_VERSION,
            device_id: fixture.device_id.clone(),
            token: fixture.token.clone(),
        },
    )
    .await;
    expect_close_code(&mut fifth, CLOSE_OVERLOADED).await;

    // Keep the first four alive until the end of the test.
    assert_eq!(first_four.len(), 4);
    let _ = std::fs::remove_dir_all(&fixture.data_dir);
}

#[tokio::test]
async fn clipboard_media_keys_and_keep_awake_reach_the_platform() {
    let fixture = start().await;
    let mut ws = connect(&fixture).await;
    hello(&mut ws, &fixture).await;

    send(
        &mut ws,
        &ClientMsg::ClipboardSet {
            text: "hello from the phone".into(),
            id: Some(1),
        },
    )
    .await;
    expect_ack(&mut ws, 1).await;

    send(&mut ws, &ClientMsg::ClipboardGet { id: Some(2) }).await;
    match recv(&mut ws).await {
        ServerMsg::Clipboard { text } => assert_eq!(text, "hello from the phone"),
        other => panic!("expected clipboard, got {other:?}"),
    }
    expect_ack(&mut ws, 2).await;

    send(
        &mut ws,
        &ClientMsg::MediaKey {
            key: MediaKey::PlayPause,
            id: Some(3),
        },
    )
    .await;
    expect_ack(&mut ws, 3).await;

    send(
        &mut ws,
        &ClientMsg::KeepAwake {
            on: true,
            id: Some(4),
        },
    )
    .await;
    expect_ack(&mut ws, 4).await;

    send(
        &mut ws,
        &ClientMsg::Power {
            action: PowerAction::Lock,
            id: Some(5),
        },
    )
    .await;
    expect_ack(&mut ws, 5).await;

    wait_for_call(
        &fixture.mock,
        MockCall::SetClipboard("hello from the phone".into()),
    )
    .await;
    let calls = fixture.mock.calls();
    assert!(calls.contains(&MockCall::MediaKey(MediaKey::PlayPause)));
    assert!(calls.contains(&MockCall::KeepAwake(true)));
    assert!(calls.contains(&MockCall::Lock));

    let _ = std::fs::remove_dir_all(&fixture.data_dir);
}

#[tokio::test]
async fn disconnecting_releases_keep_awake() {
    let fixture = start().await;
    let mut ws = connect(&fixture).await;
    hello(&mut ws, &fixture).await;

    send(
        &mut ws,
        &ClientMsg::KeepAwake {
            on: true,
            id: Some(1),
        },
    )
    .await;
    expect_ack(&mut ws, 1).await;
    assert!(fixture.mock.calls().contains(&MockCall::KeepAwake(true)));

    // A phone that vanishes must not leave the PC unable to sleep.
    let _ = ws.close(None).await;
    wait_for_call(&fixture.mock, MockCall::KeepAwake(false)).await;

    let _ = std::fs::remove_dir_all(&fixture.data_dir);
}

#[tokio::test]
async fn keep_awake_is_held_until_the_last_session_leaves() {
    let fixture = start().await;
    let mut first = connect(&fixture).await;
    hello(&mut first, &fixture).await;
    let mut second = connect(&fixture).await;
    hello(&mut second, &fixture).await;

    for ws in [&mut first, &mut second] {
        send(
            ws,
            &ClientMsg::KeepAwake {
                on: true,
                id: Some(1),
            },
        )
        .await;
        expect_ack(ws, 1).await;
    }

    let _ = first.close(None).await;
    sleep(Duration::from_millis(300)).await;
    assert!(
        !fixture.mock.calls().contains(&MockCall::KeepAwake(false)),
        "the second session still holds the request"
    );

    let _ = second.close(None).await;
    wait_for_call(&fixture.mock, MockCall::KeepAwake(false)).await;

    let _ = std::fs::remove_dir_all(&fixture.data_dir);
}

#[tokio::test]
async fn keyboard_text_and_keys_reach_the_platform() {
    let fixture = start().await;
    let mut ws = connect(&fixture).await;
    hello(&mut ws, &fixture).await;

    send(
        &mut ws,
        &ClientMsg::KeyboardText {
            text: "привет".into(),
            id: Some(21),
        },
    )
    .await;
    expect_ack(&mut ws, 21).await;

    send(
        &mut ws,
        &ClientMsg::KeyboardKey {
            key: SpecialKey::Enter,
            id: Some(22),
        },
    )
    .await;
    expect_ack(&mut ws, 22).await;

    wait_for_call(&fixture.mock, MockCall::TypeText("привет".into())).await;
    wait_for_call(&fixture.mock, MockCall::PressKey(SpecialKey::Enter)).await;

    let _ = std::fs::remove_dir_all(&fixture.data_dir);
}

#[tokio::test]
async fn file_upload_is_saved_in_the_receive_dir() {
    let fixture = start().await;
    let mut ws = connect(&fixture).await;
    hello(&mut ws, &fixture).await;

    let data = b"hello file";
    send(
        &mut ws,
        &ClientMsg::FileBegin {
            name: "note.txt".into(),
            size: data.len() as u64,
            id: Some(31),
        },
    )
    .await;
    expect_ack(&mut ws, 31).await;

    send(
        &mut ws,
        &ClientMsg::FileChunk {
            data: STANDARD.encode(&data[..5]),
        },
    )
    .await;
    send(
        &mut ws,
        &ClientMsg::FileChunk {
            data: STANDARD.encode(&data[5..]),
        },
    )
    .await;
    send(&mut ws, &ClientMsg::FileEnd { id: Some(32) }).await;

    let path = match recv(&mut ws).await {
        ServerMsg::FileSaved { name, path } => {
            assert_eq!(name, "note.txt");
            path
        }
        other => panic!("expected file_saved, got {other:?}"),
    };
    expect_ack(&mut ws, 32).await;
    assert_eq!(std::fs::read(&path).unwrap(), data);
    assert!(std::path::Path::new(&path).starts_with(fixture.data_dir.join("received")));

    let _ = std::fs::remove_dir_all(&fixture.data_dir);
}

#[tokio::test]
async fn a_dropped_upload_leaves_no_partial_file() {
    let fixture = start().await;
    let mut ws = connect(&fixture).await;
    hello(&mut ws, &fixture).await;

    send(
        &mut ws,
        &ClientMsg::FileBegin {
            name: "photo.jpg".into(),
            size: 10,
            id: Some(41),
        },
    )
    .await;
    expect_ack(&mut ws, 41).await;
    send(
        &mut ws,
        &ClientMsg::FileChunk {
            data: STANDARD.encode(b"abc"),
        },
    )
    .await;
    let path = fixture.data_dir.join("received").join("photo.jpg");
    for _ in 0..200 {
        if path.exists() {
            break;
        }
        sleep(Duration::from_millis(10)).await;
    }
    assert!(path.exists(), "the upload must create the file");

    let _ = ws.close(None).await;
    for _ in 0..300 {
        if !path.exists() {
            break;
        }
        sleep(Duration::from_millis(10)).await;
    }
    assert!(!path.exists(), "an unfinished upload must be deleted");

    let _ = std::fs::remove_dir_all(&fixture.data_dir);
}

/// Reads messages until the ack for `id` arrives, skipping `state` updates.
async fn expect_ack(ws: &mut Ws, id: u32) {
    loop {
        match recv(ws).await {
            ServerMsg::Ack { id: actual } => {
                assert_eq!(actual, id);
                return;
            }
            ServerMsg::State { .. } => {}
            other => panic!("expected ack {id}, got {other:?}"),
        }
    }
}

/// A file queued by the tray reaches the phone in one begin/chunk/end run.
#[tokio::test]
async fn pushed_file_reaches_the_phone() {
    let fixture = start().await;
    let mut ws = connect(&fixture).await;
    // `hello` already reads the welcome and the first state message.
    hello(&mut ws, &fixture).await;

    let path = fixture.data_dir.join("sent.txt");
    std::fs::write(&path, b"hello phone").unwrap();

    // The session subscribes to pushes just after the welcome; retry briefly.
    let mut queued = false;
    for _ in 0..100 {
        if fixture.state.queue_push(path.clone()).is_ok() {
            queued = true;
            break;
        }
        sleep(Duration::from_millis(10)).await;
    }
    assert!(queued, "no session accepted the push");

    match recv(&mut ws).await {
        ServerMsg::FileSendBegin { name, size } => {
            assert_eq!(name, "sent.txt");
            assert_eq!(size, 11);
        }
        other => panic!("expected file_send_begin, got {other:?}"),
    }

    let mut payload = Vec::new();
    loop {
        match recv(&mut ws).await {
            ServerMsg::FileSendChunk { data } => {
                payload.extend(STANDARD.decode(data).expect("base64 chunk"));
            }
            ServerMsg::FileSendEnd { name } => {
                assert_eq!(name, "sent.txt");
                break;
            }
            other => panic!("expected a chunk, got {other:?}"),
        }
    }
    assert_eq!(payload, b"hello phone");
    let _ = std::fs::remove_dir_all(&fixture.data_dir);
}

/// Two files queued together must reach the phone one after the other, never
/// mixed: the phone writes one file and cannot split interleaved chunks.
#[tokio::test]
async fn two_pushes_reach_the_phone_one_after_another() {
    let fixture = start().await;
    let mut ws = connect(&fixture).await;
    hello(&mut ws, &fixture).await;

    let first = fixture.data_dir.join("first.bin");
    let second = fixture.data_dir.join("second.bin");
    let first_bytes = vec![1u8; 40 * 1024];
    let second_bytes = vec![2u8; 40 * 1024];
    std::fs::write(&first, &first_bytes).unwrap();
    std::fs::write(&second, &second_bytes).unwrap();

    // Retry briefly: the session subscribes to pushes just after the welcome.
    let mut queued = false;
    for _ in 0..100 {
        if fixture.state.queue_push(first.clone()).is_ok() {
            queued = true;
            break;
        }
        sleep(Duration::from_millis(10)).await;
    }
    assert!(queued, "no session accepted the push");
    fixture.state.queue_push(second.clone()).unwrap();

    let mut current = String::new();
    let mut payload = Vec::new();
    let mut finished = false;
    while !finished {
        match timeout(Duration::from_secs(10), recv(&mut ws))
            .await
            .expect("the pushed files never finished")
        {
            ServerMsg::FileSendBegin { name, size } => {
                assert!(
                    current.is_empty(),
                    "{name} started before the last file ended"
                );
                let expected = first_bytes.len() as u64;
                assert_eq!(size, expected);
                current = name;
                payload.clear();
            }
            ServerMsg::FileSendChunk { data } => {
                assert!(!current.is_empty(), "a chunk arrived without a begin");
                payload.extend(STANDARD.decode(data).expect("base64 chunk"));
            }
            ServerMsg::FileSendEnd { name } => {
                assert_eq!(name, current, "the end frame names another file");
                let expected = if name == "first.bin" {
                    &first_bytes
                } else {
                    &second_bytes
                };
                assert_eq!(&payload, expected, "{name} arrived damaged");
                finished = name == "second.bin";
                current.clear();
            }
            other => panic!("expected a file frame, got {other:?}"),
        }
    }
    let _ = std::fs::remove_dir_all(&fixture.data_dir);
}

/// A file that vanished before the session could open it must not leave the
/// phone with a begin frame and no end frame.
#[tokio::test]
async fn a_missing_file_is_not_announced_to_the_phone() {
    let fixture = start().await;
    let mut ws = connect(&fixture).await;
    hello(&mut ws, &fixture).await;

    let path = fixture.data_dir.join("gone.bin");
    std::fs::write(&path, vec![3u8; 8 * 1024]).unwrap();
    // Queue a second file to keep the session busy, then remove the first one
    // before its worker opens it.
    let first = fixture.data_dir.join("kept.bin");
    std::fs::write(&first, vec![4u8; 8 * 1024]).unwrap();
    let mut queued = false;
    for _ in 0..100 {
        if fixture.state.queue_push(first.clone()).is_ok() {
            queued = true;
            break;
        }
        sleep(Duration::from_millis(10)).await;
    }
    assert!(queued, "no session accepted the push");
    fixture.state.queue_push(path.clone()).unwrap();
    std::fs::remove_file(&path).unwrap();

    // The kept file arrives whole; no frame ever names the removed one.
    loop {
        match timeout(Duration::from_secs(10), recv(&mut ws))
            .await
            .expect("the push never finished")
        {
            ServerMsg::FileSendBegin { name, .. } => assert_eq!(name, "kept.bin"),
            ServerMsg::FileSendChunk { .. } => {}
            ServerMsg::FileSendEnd { name } => {
                assert_eq!(name, "kept.bin");
                break;
            }
            other => panic!("expected a file frame, got {other:?}"),
        }
    }
    let _ = std::fs::remove_dir_all(&fixture.data_dir);
}

/// Without a phone the tray must not queue anything.
#[tokio::test]
async fn push_without_a_phone_is_rejected() {
    let fixture = start().await;
    let path = fixture.data_dir.join("sent.txt");
    std::fs::write(&path, b"x").unwrap();
    assert!(fixture.state.queue_push(path).is_err());
    let _ = std::fs::remove_dir_all(&fixture.data_dir);
}

/// The tray's progress bar sees a push move from zero to the full size.
#[tokio::test]
async fn pushed_file_reports_progress() {
    let fixture = start().await;
    let mut ws = connect(&fixture).await;
    hello(&mut ws, &fixture).await;

    let data = vec![7u8; 40 * 1024];
    let path = fixture.data_dir.join("progress.bin");
    std::fs::write(&path, &data).unwrap();

    let mut progress = fixture.state.subscribe_push_progress();
    let mut queued = false;
    for _ in 0..100 {
        if fixture.state.queue_push(path.clone()).is_ok() {
            queued = true;
            break;
        }
        sleep(Duration::from_millis(10)).await;
    }
    assert!(queued, "no session accepted the push");

    loop {
        match recv(&mut ws).await {
            ServerMsg::FileSendBegin { .. } | ServerMsg::FileSendChunk { .. } => {}
            ServerMsg::FileSendEnd { .. } => break,
            other => panic!("unexpected message {other:?}"),
        }
    }

    let total = data.len() as u64;
    // The last report may trail the end frame by a moment.
    for _ in 0..100 {
        if progress.borrow().as_ref().is_some_and(|p| p.sent == total) {
            break;
        }
        timeout(Duration::from_millis(100), progress.changed())
            .await
            .expect("progress never reached the full size")
            .expect("progress channel closed");
    }
    let seen = progress.borrow().clone().expect("progress was reported");
    assert_eq!(seen.name, "progress.bin");
    assert_eq!(seen.total, total);
    assert_eq!(seen.sent, total);

    let _ = std::fs::remove_dir_all(&fixture.data_dir);
}
