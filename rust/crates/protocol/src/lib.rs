//! PC Remote wire protocol, v1.
//!
//! Transport: WebSocket over TLS, text frames, UTF-8 JSON objects.
//! Every message carries a `t` tag (snake_case). Commands may carry an
//! optional `id`; when present the server replies with `ack` or `error`
//! carrying the same `id`.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Protocol version carried by `hello`/`pair`/`welcome`.
pub const PROTOCOL_VERSION: u8 = 1;

/// Maximum size of a single text message, bytes.
pub const MAX_MESSAGE_SIZE: usize = 4096;

/// Default listening port.
pub const DEFAULT_PORT: u16 = 47800;

/// Maximum absolute mouse delta accepted from a client.
pub const MAX_MOUSE_DELTA: i32 = 2000;

/// Maximum length of a device name, characters.
pub const MAX_DEVICE_NAME_LEN: usize = 64;

/// Maximum length of a device id, characters. Pairing clients send a UUID.
pub const MAX_DEVICE_ID_LEN: usize = 64;

/// Maximum size of a clipboard payload in UTF-8 bytes, counting the escapes
/// JSON adds. Measured in bytes, not characters: 1500 CJK characters take 4500
/// bytes and 1500 emoji 6000, which overflowed [`MAX_MESSAGE_SIZE`]. The value
/// leaves room for the envelope of a `clipboard_set` frame.
pub const MAX_CLIPBOARD_BYTES: usize = 3800;

/// Maximum size of text typed by one `keyboard_text` frame, in bytes of the
/// serialized JSON string. The client splits longer text into several frames.
pub const MAX_KEYBOARD_BYTES: usize = 3800;

/// Maximum length of a received file name, characters.
pub const MAX_FILE_NAME_LEN: usize = 128;

/// Maximum size of a file accepted from a phone, bytes.
pub const MAX_FILE_SIZE: u64 = 100 * 1024 * 1024;

/// Raw bytes carried by one `file_chunk` after base64 decoding.
pub const FILE_CHUNK_BYTES: usize = 2048;

/// Maximum length of the base64 `data` field of one `file_chunk`.
pub const MAX_FILE_CHUNK_B64_LEN: usize = FILE_CHUNK_BYTES.div_ceil(3) * 4;

/// Raw bytes carried by one `file_send_chunk` that the PC pushes to the phone.
/// Larger than the upload chunk: the PC writes frames, and the phone only
/// reads them, so a bigger frame is safe and faster.
pub const FILE_PUSH_CHUNK_BYTES: usize = 16 * 1024;

/// Bytes one character takes inside a JSON string, escapes included.
fn json_len(c: char) -> usize {
    match c {
        '"' | '\\' | '\u{8}' | '\u{c}' | '\n' | '\r' | '\t' => 2,
        // Other control characters become `\u00XX`.
        c if (c as u32) < 0x20 => 6,
        c => c.len_utf8(),
    }
}

/// Size of `text` once serialized into a JSON string.
pub fn json_escaped_len(text: &str) -> usize {
    text.chars().map(json_len).sum()
}

/// Cuts `text` down to [`MAX_CLIPBOARD_BYTES`] on a character boundary, so a
/// long PC clipboard still yields a valid frame.
pub fn fit_clipboard(text: &str) -> String {
    if json_escaped_len(text) <= MAX_CLIPBOARD_BYTES {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len().min(MAX_CLIPBOARD_BYTES));
    let mut used = 0;
    for c in text.chars() {
        let cost = json_len(c);
        if used + cost > MAX_CLIPBOARD_BYTES {
            break;
        }
        used += cost;
        out.push(c);
    }
    out
}

/// WebSocket close code: message too big (RFC 6455).
pub const CLOSE_TOO_BIG: u16 = 1009;
/// WebSocket close code: unsupported protocol version.
pub const CLOSE_UNSUPPORTED_VERSION: u16 = 4400;
/// WebSocket close code: authentication failed.
pub const CLOSE_UNAUTHORIZED: u16 = 4401;
/// WebSocket close code: authentication rate limit hit.
pub const CLOSE_RATE_LIMITED: u16 = 4429;
/// WebSocket close code: too many concurrent sessions.
pub const CLOSE_OVERLOADED: u16 = 4503;

/// Time allowed between opening the socket and sending `hello`/`pair`.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// Time allowed for the HTTP WebSocket upgrade after the TLS handshake.
pub const WS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// Lifetime of a pairing window / one-time code.
pub const PAIRING_WINDOW: Duration = Duration::from_secs(120);
/// Debounce for outbound `state` messages.
pub const STATE_DEBOUNCE: Duration = Duration::from_millis(50);
/// Server WebSocket ping interval.
pub const PING_INTERVAL: Duration = Duration::from_secs(10);
/// Close the connection when no pong arrives within this window.
pub const PONG_TIMEOUT: Duration = Duration::from_secs(25);
/// Ignore mouse input for this long after `display_off`.
pub const DISPLAY_OFF_MOUSE_IGNORE: Duration = Duration::from_millis(1500);
/// Delay before replying to a failed authentication attempt.
pub const AUTH_FAILURE_DELAY: Duration = Duration::from_millis(300);
/// Maximum concurrent sessions.
pub const MAX_SESSIONS: usize = 4;

/// A command sent by the Android client.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ClientMsg {
    Hello {
        ver: u8,
        device_id: String,
        token: String,
    },
    Pair {
        ver: u8,
        device_id: String,
        device_name: String,
        code: String,
    },
    VolumeSet {
        value: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
    },
    VolumeMute {
        on: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
    },
    Power {
        action: PowerAction,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
    },
    MouseMove {
        dx: i16,
        dy: i16,
    },
    MouseButton {
        btn: Button,
        act: Action,
    },
    MouseScroll {
        dx: i16,
        dy: i16,
    },
    GetState {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
    },
    /// Reads the PC clipboard as plain text.
    ClipboardGet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
    },
    /// Replaces the PC clipboard with plain text.
    ClipboardSet {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
    },
    /// Media transport key on the PC.
    MediaKey {
        key: MediaKey,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
    },
    /// Stops (`on: true`) or resumes the PC sleep/display timers.
    KeepAwake {
        on: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
    },
    /// Types text into the window that has the keyboard focus.
    KeyboardText {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
    },
    /// Presses one key that does not produce text by itself.
    KeyboardKey {
        key: SpecialKey,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
    },
    /// Starts an upload. The server opens `<download dir>/<name>`.
    FileBegin {
        name: String,
        size: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
    },
    /// One base64 chunk of the file opened by the last `file_begin`.
    FileChunk {
        data: String,
    },
    /// Ends the upload and reports where the file was saved.
    FileEnd {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
    },
}

impl ClientMsg {
    /// Whether the message may be processed before authentication.
    pub fn is_preauth_allowed(&self) -> bool {
        matches!(self, ClientMsg::Hello { .. } | ClientMsg::Pair { .. })
    }

    /// Whether the message is a high-rate mouse event that is never acked.
    pub fn is_mouse(&self) -> bool {
        matches!(
            self,
            ClientMsg::MouseMove { .. } | ClientMsg::MouseScroll { .. }
        )
    }

    /// Whether the message is a high-rate file chunk that is never acked.
    /// Chunks have their own rate budget so a transfer cannot be starved by
    /// commands, and so the 20/s command budget does not stall it.
    pub fn is_bulk(&self) -> bool {
        matches!(self, ClientMsg::FileChunk { .. })
    }

    /// Validates protocol version and field ranges.
    pub fn validate(&self) -> Result<(), ValidationError> {
        match self {
            ClientMsg::Hello { ver, .. } | ClientMsg::Pair { ver, .. } => {
                if *ver != PROTOCOL_VERSION {
                    return Err(ValidationError::UnsupportedVersion(*ver));
                }
            }
            _ => {}
        }

        match self {
            ClientMsg::Hello { device_id, .. } | ClientMsg::Pair { device_id, .. } => {
                if device_id.is_empty()
                    || device_id.chars().count() > MAX_DEVICE_ID_LEN
                    || device_id.chars().any(char::is_control)
                {
                    return Err(ValidationError::InvalidDeviceId);
                }
            }
            _ => {}
        }

        match self {
            ClientMsg::Pair { device_name, .. } => {
                if device_name.is_empty()
                    || device_name.chars().count() > MAX_DEVICE_NAME_LEN
                    || device_name.chars().any(char::is_control)
                {
                    return Err(ValidationError::InvalidDeviceName);
                }
            }
            ClientMsg::VolumeSet { value, .. } => {
                if *value > 100 {
                    return Err(ValidationError::VolumeOutOfRange(*value));
                }
            }
            ClientMsg::MouseMove { dx, dy } | ClientMsg::MouseScroll { dx, dy } => {
                if i32::from(*dx).abs() > MAX_MOUSE_DELTA || i32::from(*dy).abs() > MAX_MOUSE_DELTA
                {
                    return Err(ValidationError::MouseDeltaOutOfRange);
                }
            }
            ClientMsg::ClipboardSet { text, .. } => {
                if json_escaped_len(text) > MAX_CLIPBOARD_BYTES {
                    return Err(ValidationError::ClipboardTooLong);
                }
            }
            ClientMsg::KeyboardText { text, .. } => {
                if text.is_empty() || json_escaped_len(text) > MAX_KEYBOARD_BYTES {
                    return Err(ValidationError::KeyboardTextInvalid);
                }
            }
            ClientMsg::FileBegin { name, size, .. } => {
                if name.is_empty()
                    || name.chars().count() > MAX_FILE_NAME_LEN
                    || name
                        .chars()
                        .any(|c| c.is_control() || c == '/' || c == '\\')
                {
                    return Err(ValidationError::InvalidFileName);
                }
                if *size > MAX_FILE_SIZE {
                    return Err(ValidationError::FileTooLarge(*size));
                }
            }
            ClientMsg::FileChunk { data } => {
                if data.len() > MAX_FILE_CHUNK_B64_LEN {
                    return Err(ValidationError::FileChunkTooLarge);
                }
            }
            _ => {}
        }

        Ok(())
    }
}

/// A message sent by the server.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ServerMsg {
    Welcome {
        ver: u8,
        server_name: String,
        os: String,
    },
    Paired {
        token: String,
    },
    State {
        volume: u8,
        muted: bool,
    },
    /// Reply to `clipboard_get`; `text` is empty when the clipboard holds no
    /// plain text.
    Clipboard {
        text: String,
    },
    /// Reply to `file_end`: where the received file was written.
    FileSaved {
        name: String,
        path: String,
    },
    /// Starts a file the PC sends to the phone.
    FileSendBegin {
        name: String,
        size: u64,
    },
    /// One base64 chunk of the file started by `file_send_begin`.
    FileSendChunk {
        data: String,
    },
    /// Ends the pushed file; the phone keeps what it received.
    FileSendEnd {
        name: String,
    },
    Ack {
        id: u32,
    },
    Error {
        code: ErrorCode,
        msg: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
    },
}

impl ServerMsg {
    /// Builds an `error` message.
    pub fn error(code: ErrorCode, msg: impl Into<String>, id: Option<u32>) -> Self {
        ServerMsg::Error {
            code,
            msg: msg.into(),
            id,
        }
    }

    /// Serializes the message to a compact JSON string.
    pub fn to_json(&self) -> String {
        // Serialization of these types cannot fail: no maps with non-string
        // keys, no non-finite numbers.
        serde_json::to_string(self).expect("protocol message serialization is infallible")
    }
}

/// Power actions supported by `power`.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PowerAction {
    Shutdown,
    Sleep,
    DisplayOff,
    Lock,
    Reboot,
}

/// Media transport keys supported by `media_key`.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MediaKey {
    PlayPause,
    Next,
    Prev,
    Stop,
}

/// Keys sent by `keyboard_key`. Text goes through `keyboard_text` instead.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SpecialKey {
    Enter,
    Backspace,
    Tab,
    Escape,
    Delete,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
}

/// Mouse button identifiers.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    Left,
    Right,
    Middle,
}

/// Mouse button transition.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Click,
    Down,
    Up,
}

/// Protocol error codes.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    BadRequest,
    UnsupportedVersion,
    Unauthorized,
    RateLimited,
    PlatformError,
    NotSupported,
    Internal,
}

impl ErrorCode {
    /// Stable wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::BadRequest => "bad_request",
            ErrorCode::UnsupportedVersion => "unsupported_version",
            ErrorCode::Unauthorized => "unauthorized",
            ErrorCode::RateLimited => "rate_limited",
            ErrorCode::PlatformError => "platform_error",
            ErrorCode::NotSupported => "not_supported",
            ErrorCode::Internal => "internal",
        }
    }
}

impl std::fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Errors produced while parsing an untrusted client message.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    #[error("invalid JSON: {0}")]
    InvalidJson(String),
    #[error("unknown message type: {0}")]
    UnknownType(String),
}

/// Parses a client message, distinguishing bad JSON from an unknown `t`.
pub fn parse_client_msg(text: &str) -> Result<ClientMsg, ParseError> {
    #[derive(Deserialize)]
    struct TagOnly {
        t: String,
    }

    let tag: TagOnly =
        serde_json::from_str(text).map_err(|e| ParseError::InvalidJson(e.to_string()))?;

    match tag.t.as_str() {
        "hello" => from_str(text),
        "pair" => from_str(text),
        "volume_set" => from_str(text),
        "volume_mute" => from_str(text),
        "power" => from_str(text),
        "mouse_move" => from_str(text),
        "mouse_button" => from_str(text),
        "mouse_scroll" => from_str(text),
        "get_state" => from_str(text),
        "clipboard_get" => from_str(text),
        "clipboard_set" => from_str(text),
        "media_key" => from_str(text),
        "keep_awake" => from_str(text),
        "keyboard_text" => from_str(text),
        "keyboard_key" => from_str(text),
        "file_begin" => from_str(text),
        "file_chunk" => from_str(text),
        "file_end" => from_str(text),
        other => Err(ParseError::UnknownType(other.to_owned())),
    }
}

fn from_str<T: DeserializeOwned>(text: &str) -> Result<T, ParseError> {
    serde_json::from_str(text).map_err(|e| ParseError::InvalidJson(e.to_string()))
}

/// Client message failed validation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ValidationError {
    #[error("unsupported protocol version {0}")]
    UnsupportedVersion(u8),
    #[error("device name is empty, has control characters, or is longer than {MAX_DEVICE_NAME_LEN} characters")]
    InvalidDeviceName,
    #[error("device id is empty, has control characters, or is longer than {MAX_DEVICE_ID_LEN} characters")]
    InvalidDeviceId,
    #[error("volume {0} is out of range 0..=100")]
    VolumeOutOfRange(u8),
    #[error("mouse delta exceeds +/-{MAX_MOUSE_DELTA}")]
    MouseDeltaOutOfRange,
    #[error("clipboard text is longer than {MAX_CLIPBOARD_BYTES} bytes")]
    ClipboardTooLong,
    #[error("keyboard text is empty or longer than {MAX_KEYBOARD_BYTES} bytes")]
    KeyboardTextInvalid,
    #[error("file name is empty, has control characters, separators, or is longer than {MAX_FILE_NAME_LEN} characters")]
    InvalidFileName,
    #[error("file size {0} exceeds {MAX_FILE_SIZE} bytes")]
    FileTooLarge(u64),
    #[error("file chunk is longer than {MAX_FILE_CHUNK_B64_LEN} base64 bytes")]
    FileChunkTooLarge,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn value<T: Serialize>(msg: &T) -> Value {
        serde_json::to_value(msg).expect("serializable")
    }

    fn roundtrip<T>(msg: &T) -> T
    where
        T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug,
    {
        let text = serde_json::to_string(msg).expect("serializable");
        serde_json::from_str(&text).expect("deserializable")
    }

    #[test]
    fn hello_deserializes_and_serializes() {
        let text = r#"{"t":"hello","ver":1,"device_id":"b1c2","token":"secret"}"#;
        let msg: ClientMsg = serde_json::from_str(text).unwrap();
        assert_eq!(
            msg,
            ClientMsg::Hello {
                ver: 1,
                device_id: "b1c2".into(),
                token: "secret".into(),
            }
        );
        assert_eq!(value(&msg), serde_json::from_str::<Value>(text).unwrap());
        assert_eq!(roundtrip(&msg), msg);
    }

    #[test]
    fn volume_set_example() {
        let text = r#"{"t":"volume_set","value":55,"id":12}"#;
        let msg = parse_client_msg(text).unwrap();
        assert_eq!(
            msg,
            ClientMsg::VolumeSet {
                value: 55,
                id: Some(12)
            }
        );
        assert_eq!(value(&msg), serde_json::from_str::<Value>(text).unwrap());
    }

    #[test]
    fn mouse_move_example() {
        let text = r#"{"t":"mouse_move","dx":7,"dy":-3}"#;
        let msg = parse_client_msg(text).unwrap();
        assert_eq!(msg, ClientMsg::MouseMove { dx: 7, dy: -3 });
        assert_eq!(value(&msg), serde_json::from_str::<Value>(text).unwrap());
    }

    #[test]
    fn state_example() {
        let text = r#"{"t":"state","volume":55,"muted":false}"#;
        let msg: ServerMsg = serde_json::from_str(text).unwrap();
        assert_eq!(
            msg,
            ServerMsg::State {
                volume: 55,
                muted: false
            }
        );
        assert_eq!(value(&msg), serde_json::from_str::<Value>(text).unwrap());
    }

    #[test]
    fn absent_id_is_not_serialized() {
        let msg = ClientMsg::VolumeSet {
            value: 10,
            id: None,
        };
        assert_eq!(
            value(&msg),
            json!({"t": "volume_set", "value": 10}),
            "None id must be skipped"
        );

        let get = ClientMsg::GetState { id: None };
        assert_eq!(value(&get), json!({"t": "get_state"}));
    }

    #[test]
    fn ids_roundtrip_for_every_command() {
        let commands = [
            ClientMsg::VolumeSet {
                value: 1,
                id: Some(1),
            },
            ClientMsg::VolumeMute {
                on: true,
                id: Some(2),
            },
            ClientMsg::Power {
                action: PowerAction::Sleep,
                id: Some(3),
            },
            ClientMsg::GetState { id: Some(4) },
        ];
        for cmd in commands {
            assert_eq!(roundtrip(&cmd), cmd);
        }
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let msg = parse_client_msg(r#"{"t":"get_state","id":5,"future":true}"#).unwrap();
        assert_eq!(msg, ClientMsg::GetState { id: Some(5) });
    }

    #[test]
    fn unknown_type_is_reported() {
        let err = parse_client_msg(r#"{"t":"keyboard_type","text":"hi"}"#).unwrap_err();
        assert_eq!(err, ParseError::UnknownType("keyboard_type".into()));
    }

    #[test]
    fn malformed_json_is_reported() {
        assert!(matches!(
            parse_client_msg("{oops"),
            Err(ParseError::InvalidJson(_))
        ));
        assert!(matches!(
            parse_client_msg(r#"{"id":1}"#),
            Err(ParseError::InvalidJson(_))
        ));
    }

    #[test]
    fn all_client_variants_roundtrip() {
        let messages = [
            ClientMsg::Hello {
                ver: 1,
                device_id: "dev".into(),
                token: "tok".into(),
            },
            ClientMsg::Pair {
                ver: 1,
                device_id: "dev".into(),
                device_name: "Pixel".into(),
                code: "code".into(),
            },
            ClientMsg::VolumeSet {
                value: 100,
                id: None,
            },
            ClientMsg::VolumeMute {
                on: false,
                id: None,
            },
            ClientMsg::Power {
                action: PowerAction::DisplayOff,
                id: Some(7),
            },
            ClientMsg::MouseMove {
                dx: -2000,
                dy: 2000,
            },
            ClientMsg::MouseButton {
                btn: Button::Right,
                act: Action::Down,
            },
            ClientMsg::MouseScroll { dx: 0, dy: -120 },
            ClientMsg::GetState { id: None },
            ClientMsg::ClipboardGet { id: Some(8) },
            ClientMsg::ClipboardSet {
                text: "привет".into(),
                id: Some(9),
            },
            ClientMsg::MediaKey {
                key: MediaKey::PlayPause,
                id: None,
            },
            ClientMsg::KeepAwake {
                on: true,
                id: Some(10),
            },
            ClientMsg::KeyboardText {
                text: "hello".into(),
                id: Some(11),
            },
            ClientMsg::KeyboardKey {
                key: SpecialKey::Enter,
                id: None,
            },
            ClientMsg::FileBegin {
                name: "photo.jpg".into(),
                size: 4096,
                id: Some(12),
            },
            ClientMsg::FileChunk {
                data: "AAEC".into(),
            },
            ClientMsg::FileEnd { id: Some(13) },
        ];
        for msg in messages {
            assert_eq!(roundtrip(&msg), msg);
            assert_eq!(msg.validate(), Ok(()));
        }
    }

    #[test]
    fn all_server_variants_roundtrip() {
        let messages = [
            ServerMsg::Welcome {
                ver: 1,
                server_name: "DESKTOP".into(),
                os: "windows".into(),
            },
            ServerMsg::Paired {
                token: "tok".into(),
            },
            ServerMsg::State {
                volume: 0,
                muted: true,
            },
            ServerMsg::Clipboard {
                text: "clip".into(),
            },
            ServerMsg::FileSaved {
                name: "photo.jpg".into(),
                path: "C:\\Users\\me\\Downloads\\PC Remote\\photo.jpg".into(),
            },
            ServerMsg::FileSendBegin {
                name: "report.pdf".into(),
                size: 4096,
            },
            ServerMsg::FileSendChunk {
                data: "AAEC".into(),
            },
            ServerMsg::FileSendEnd {
                name: "report.pdf".into(),
            },
            ServerMsg::Ack { id: 42 },
            ServerMsg::Error {
                code: ErrorCode::BadRequest,
                msg: "bad".into(),
                id: None,
            },
            ServerMsg::Error {
                code: ErrorCode::Unauthorized,
                msg: "no".into(),
                id: Some(9),
            },
        ];
        for msg in messages {
            assert_eq!(roundtrip(&msg), msg);
            let json = serde_json::to_value(&msg).unwrap();
            assert!(json.get("t").and_then(Value::as_str).is_some());
            if let ServerMsg::Error { id, .. } = &msg {
                assert_eq!(json.get("id").is_some(), id.is_some());
            }
        }
    }

    #[test]
    fn error_codes_use_snake_case() {
        let pairs = [
            (ErrorCode::BadRequest, "bad_request"),
            (ErrorCode::UnsupportedVersion, "unsupported_version"),
            (ErrorCode::Unauthorized, "unauthorized"),
            (ErrorCode::RateLimited, "rate_limited"),
            (ErrorCode::PlatformError, "platform_error"),
            (ErrorCode::NotSupported, "not_supported"),
            (ErrorCode::Internal, "internal"),
        ];
        for (code, name) in pairs {
            assert_eq!(code.as_str(), name);
            assert_eq!(serde_json::to_value(code).unwrap(), json!(name));
        }
    }

    #[test]
    fn power_and_mouse_enums_are_lowercase() {
        assert_eq!(
            serde_json::to_value(PowerAction::Shutdown).unwrap(),
            json!("shutdown")
        );
        assert_eq!(
            serde_json::to_value(PowerAction::Sleep).unwrap(),
            json!("sleep")
        );
        assert_eq!(
            serde_json::to_value(PowerAction::DisplayOff).unwrap(),
            json!("display_off")
        );
        assert_eq!(
            serde_json::to_value(PowerAction::Lock).unwrap(),
            json!("lock")
        );
        assert_eq!(
            serde_json::to_value(PowerAction::Reboot).unwrap(),
            json!("reboot")
        );
        assert_eq!(
            serde_json::to_value(MediaKey::PlayPause).unwrap(),
            json!("play_pause")
        );
        assert_eq!(serde_json::to_value(MediaKey::Next).unwrap(), json!("next"));
        assert_eq!(
            serde_json::to_value(Button::Middle).unwrap(),
            json!("middle")
        );
        assert_eq!(serde_json::to_value(Action::Click).unwrap(), json!("click"));
        assert_eq!(
            serde_json::to_value(SpecialKey::PageDown).unwrap(),
            json!("page_down")
        );
        assert_eq!(
            serde_json::to_value(SpecialKey::Backspace).unwrap(),
            json!("backspace")
        );
    }

    #[test]
    fn validation_rejects_bad_values() {
        assert_eq!(
            ClientMsg::VolumeSet {
                value: 101,
                id: None
            }
            .validate(),
            Err(ValidationError::VolumeOutOfRange(101))
        );
        assert_eq!(
            ClientMsg::MouseMove { dx: 2001, dy: 0 }.validate(),
            Err(ValidationError::MouseDeltaOutOfRange)
        );
        assert_eq!(
            ClientMsg::MouseScroll { dx: 0, dy: -2001 }.validate(),
            Err(ValidationError::MouseDeltaOutOfRange)
        );
        assert_eq!(
            ClientMsg::Hello {
                ver: 2,
                device_id: "d".into(),
                token: "t".into()
            }
            .validate(),
            Err(ValidationError::UnsupportedVersion(2))
        );
        assert_eq!(
            ClientMsg::Pair {
                ver: 1,
                device_id: "d".into(),
                device_name: "x".repeat(65),
                code: "c".into()
            }
            .validate(),
            Err(ValidationError::InvalidDeviceName)
        );
        assert_eq!(
            ClientMsg::Pair {
                ver: 1,
                device_id: "d".into(),
                device_name: String::new(),
                code: "c".into()
            }
            .validate(),
            Err(ValidationError::InvalidDeviceName)
        );
        assert_eq!(
            ClientMsg::ClipboardSet {
                text: "x".repeat(MAX_CLIPBOARD_BYTES + 1),
                id: None
            }
            .validate(),
            Err(ValidationError::ClipboardTooLong)
        );
        assert_eq!(
            ClientMsg::ClipboardSet {
                text: "x".repeat(MAX_CLIPBOARD_BYTES),
                id: None
            }
            .validate(),
            Ok(())
        );
    }

    #[test]
    fn keyboard_and_file_validation() {
        let text = |text: &str| ClientMsg::KeyboardText {
            text: text.to_owned(),
            id: None,
        };
        assert_eq!(text("привет").validate(), Ok(()));
        assert_eq!(
            text("").validate(),
            Err(ValidationError::KeyboardTextInvalid)
        );
        assert_eq!(
            text(&"x".repeat(MAX_KEYBOARD_BYTES + 1)).validate(),
            Err(ValidationError::KeyboardTextInvalid)
        );

        let begin = |name: &str, size: u64| ClientMsg::FileBegin {
            name: name.to_owned(),
            size,
            id: None,
        };
        assert_eq!(begin("photo.jpg", MAX_FILE_SIZE).validate(), Ok(()));
        assert_eq!(
            begin("../secret.txt", 1).validate(),
            Err(ValidationError::InvalidFileName)
        );
        assert_eq!(
            begin("dir\\file.txt", 1).validate(),
            Err(ValidationError::InvalidFileName)
        );
        assert_eq!(
            begin("", 1).validate(),
            Err(ValidationError::InvalidFileName)
        );
        assert_eq!(
            begin(&"a".repeat(MAX_FILE_NAME_LEN + 1), 1).validate(),
            Err(ValidationError::InvalidFileName)
        );
        assert_eq!(
            begin("big.bin", MAX_FILE_SIZE + 1).validate(),
            Err(ValidationError::FileTooLarge(MAX_FILE_SIZE + 1))
        );

        let chunk = |len: usize| ClientMsg::FileChunk {
            data: "A".repeat(len),
        };
        assert_eq!(chunk(MAX_FILE_CHUNK_B64_LEN).validate(), Ok(()));
        assert_eq!(
            chunk(MAX_FILE_CHUNK_B64_LEN + 1).validate(),
            Err(ValidationError::FileChunkTooLarge)
        );
    }

    #[test]
    fn file_chunks_bypass_the_command_budget() {
        assert!(ClientMsg::FileChunk {
            data: String::new()
        }
        .is_bulk());
        assert!(!ClientMsg::KeyboardText {
            text: "x".into(),
            id: None
        }
        .is_bulk());
    }

    #[test]
    fn clipboard_limit_is_measured_in_bytes() {
        // Cyrillic is two bytes per character and still fits.
        let cyrillic = "Ж".repeat(1500);
        assert_eq!(cyrillic.len(), 3000);
        assert_eq!(
            ClientMsg::ClipboardSet {
                text: cyrillic,
                id: None
            }
            .validate(),
            Ok(())
        );

        // CJK (3 bytes) and emoji (4 bytes) used to overflow the 4 KiB frame.
        for text in ["漢".repeat(1500), "😀".repeat(1500)] {
            assert_eq!(
                ClientMsg::ClipboardSet { text, id: None }.validate(),
                Err(ValidationError::ClipboardTooLong)
            );
        }
    }

    #[test]
    fn escaped_text_is_counted_like_serde_does() {
        // Quotes and backslashes double, control characters take six bytes.
        assert_eq!(json_escaped_len("a\"b"), 4);
        assert_eq!(json_escaped_len("\\"), 2);
        assert_eq!(json_escaped_len("\u{1}"), 6);

        let quotes = "\"".repeat(MAX_CLIPBOARD_BYTES / 2 + 1);
        assert_eq!(
            ClientMsg::ClipboardSet {
                text: quotes,
                id: None
            }
            .validate(),
            Err(ValidationError::ClipboardTooLong)
        );
    }

    #[test]
    fn fit_clipboard_keeps_frames_inside_the_limit() {
        let long = "😀".repeat(2000);
        let fitted = fit_clipboard(&long);
        assert!(json_escaped_len(&fitted) <= MAX_CLIPBOARD_BYTES);
        // Cut on a character boundary, never in the middle of a code point.
        assert!(fitted.chars().all(|c| c == '😀'));
        assert_eq!(fit_clipboard("short"), "short");
    }

    #[test]
    fn device_fields_reject_control_characters_and_overlong_ids() {
        let hello = |id: &str| ClientMsg::Hello {
            ver: 1,
            device_id: id.to_owned(),
            token: "t".into(),
        };
        assert_eq!(
            hello("a\nb").validate(),
            Err(ValidationError::InvalidDeviceId)
        );
        assert_eq!(
            hello(&"a".repeat(MAX_DEVICE_ID_LEN + 1)).validate(),
            Err(ValidationError::InvalidDeviceId)
        );
        assert_eq!(
            ClientMsg::Pair {
                ver: 1,
                device_id: "ok".into(),
                device_name: "bad\u{7f}name".into(),
                code: "ABCD2345".into(),
            }
            .validate(),
            Err(ValidationError::InvalidDeviceName)
        );
    }

    #[test]
    fn auth_messages_are_preauth_only() {
        assert!(ClientMsg::Hello {
            ver: 1,
            device_id: "d".into(),
            token: "t".into()
        }
        .is_preauth_allowed());
        assert!(!ClientMsg::GetState { id: None }.is_preauth_allowed());
        assert!(ClientMsg::MouseMove { dx: 0, dy: 0 }.is_mouse());
        assert!(!ClientMsg::MouseButton {
            btn: Button::Left,
            act: Action::Click
        }
        .is_mouse());
    }

    #[test]
    fn server_error_helper_skips_absent_id() {
        let msg = ServerMsg::error(ErrorCode::BadRequest, "boom", None);
        assert_eq!(
            value(&msg),
            json!({"t": "error", "code": "bad_request", "msg": "boom"})
        );
    }

    #[test]
    fn close_codes_match_spec() {
        assert_eq!(CLOSE_TOO_BIG, 1009);
        assert_eq!(CLOSE_UNSUPPORTED_VERSION, 4400);
        assert_eq!(CLOSE_UNAUTHORIZED, 4401);
        assert_eq!(CLOSE_RATE_LIMITED, 4429);
        assert_eq!(CLOSE_OVERLOADED, 4503);
        assert_eq!(PROTOCOL_VERSION, 1);
        assert_eq!(MAX_MESSAGE_SIZE, 4096);
        assert_eq!(DEFAULT_PORT, 47800);
    }
}
