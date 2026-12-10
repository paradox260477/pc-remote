package ru.pcremote.app.net

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put

/** Protocol version understood by this client. */
const val PROTOCOL_VERSION: Int = 1

/** Maximum device name length accepted by the server. */
const val MAX_DEVICE_NAME_LEN: Int = 64

/**
 * Maximum clipboard payload in UTF-8 bytes, JSON escapes included.
 *
 * Measured in bytes, not characters: the server caps the whole frame at 4 KiB,
 * which 1500 CJK characters (4500 bytes) or emoji (6000 bytes) exceeded.
 */
const val MAX_CLIPBOARD_BYTES: Int = 3800

/** Maximum text typed by one `keyboard_text` frame, in JSON bytes. */
const val MAX_KEYBOARD_BYTES: Int = 3800

/** Maximum file name length accepted by the server. */
const val MAX_FILE_NAME_LEN: Int = 128

/** Maximum file size accepted by the server, bytes. */
const val MAX_FILE_SIZE: Long = 100L * 1024 * 1024

/** Raw bytes in one `file_chunk` before base64 encoding. */
const val FILE_CHUNK_BYTES: Int = 2048

/** Maximum length of the base64 `data` field of one `file_chunk`. */
const val MAX_FILE_CHUNK_B64_LEN: Int = (FILE_CHUNK_BYTES + 2) / 3 * 4

/** Raw bytes in one `file_send_chunk` that the PC pushes to the phone. */
const val FILE_PUSH_CHUNK_BYTES: Int = 16 * 1024

/** Bytes one code point takes inside a JSON string, escapes included. */
private fun jsonLength(codePoint: Int): Int = when {
    codePoint == '"'.code || codePoint == '\\'.code ||
        codePoint == 0x08 || codePoint == 0x0C ||
        codePoint == 0x0A || codePoint == 0x0D || codePoint == 0x09 -> 2
    codePoint < 0x20 -> 6
    codePoint < 0x80 -> 1
    codePoint < 0x800 -> 2
    codePoint < 0x10000 -> 3
    else -> 4
}

/** Size of [text] once it is serialized into a JSON string. */
fun jsonEscapedLen(text: String): Int {
    var total = 0
    var index = 0
    while (index < text.length) {
        val codePoint = text.codePointAt(index)
        total += jsonLength(codePoint)
        index += Character.charCount(codePoint)
    }
    return total
}

/**
 * Cuts [text] down to [MAX_CLIPBOARD_BYTES] on a character boundary, so a long
 * phone clipboard still produces a frame the server accepts.
 */
fun clipForClipboard(text: String): String {
    if (jsonEscapedLen(text) <= MAX_CLIPBOARD_BYTES) return text

    val out = StringBuilder(text.length)
    var used = 0
    var index = 0
    while (index < text.length) {
        val codePoint = text.codePointAt(index)
        val cost = jsonLength(codePoint)
        if (used + cost > MAX_CLIPBOARD_BYTES) break
        used += cost
        out.appendCodePoint(codePoint)
        index += Character.charCount(codePoint)
    }
    return out.toString()
}

/**
 * Splits [text] into frames the server accepts, in order and on character
 * boundaries, so long text can be typed with several `keyboard_text` commands.
 */
fun splitForKeyboard(text: String): List<String> {
    if (text.isEmpty()) return emptyList()
    val frames = mutableListOf<String>()
    val out = StringBuilder()
    var used = 0
    var index = 0
    while (index < text.length) {
        val codePoint = text.codePointAt(index)
        val cost = jsonLength(codePoint)
        if (used + cost > MAX_KEYBOARD_BYTES && out.isNotEmpty()) {
            frames += out.toString()
            out.setLength(0)
            used = 0
        }
        used += cost
        out.appendCodePoint(codePoint)
        index += Character.charCount(codePoint)
    }
    if (out.isNotEmpty()) frames += out.toString()
    return frames
}

/** Commands sent by the client to the server. */
sealed interface ClientCommand {
    /** `hello` authenticates the device. It never carries an `id`. */
    data class Hello(val deviceId: String, val token: String) : ClientCommand

    /** `pair` redeems a one-time QR code and returns a permanent token. */
    data class Pair(
        val deviceId: String,
        val deviceName: String,
        val code: String,
    ) : ClientCommand

    data class VolumeSet(val value: Int) : ClientCommand

    data class Mute(val on: Boolean) : ClientCommand

    data class Power(val action: PowerAction) : ClientCommand

    /** Relative pointer movement in pixels. Sent without an `id` like all mouse commands. */
    data class MouseMove(val dx: Int, val dy: Int) : ClientCommand

    data class MousePress(
        val button: MouseButton,
        val action: MouseAction,
    ) : ClientCommand

    /** Wheel movement in WHEEL_DELTA units; 120 is one notch, positive `dy` scrolls up. */
    data class MouseScroll(val dx: Int, val dy: Int) : ClientCommand

    data object GetState : ClientCommand

    /** Reads the PC clipboard; the server answers with [ServerMessage.Clipboard]. */
    data object ClipboardGet : ClientCommand

    data class ClipboardSet(val text: String) : ClientCommand

    data class MediaControl(val key: MediaKey) : ClientCommand

    /** Keeps the PC awake while `on`, or lets it sleep again. */
    data class KeepAwake(val on: Boolean) : ClientCommand

    /** Types text into the window that has focus on the PC. */
    data class KeyboardText(val text: String) : ClientCommand

    /** Presses one key that does not produce text by itself. */
    data class KeyboardKey(val key: SpecialKey) : ClientCommand

    /** Starts an upload. The server opens it in its receive folder. */
    data class FileBegin(val name: String, val size: Long) : ClientCommand

    /** One base64 chunk of the file opened by [FileBegin]. */
    data class FileChunk(val base64: String) : ClientCommand

    /** Ends the upload; the server answers with [ServerMessage.FileSaved]. */
    data object FileEnd : ClientCommand
}

enum class PowerAction(val wire: String) {
    Shutdown("shutdown"),
    Sleep("sleep"),
    DisplayOff("display_off"),
    Lock("lock"),
    Reboot("reboot"),
}

enum class MediaKey(val wire: String) {
    PlayPause("play_pause"),
    Next("next"),
    Prev("prev"),
    Stop("stop"),
}

enum class MouseButton(val wire: String) {
    Left("left"),
    Right("right"),
    Middle("middle"),
}

enum class MouseAction(val wire: String) {
    Click("click"),
    Down("down"),
    Up("up"),
}

/** Keys sent by [ClientCommand.KeyboardKey]. */
enum class SpecialKey(val wire: String) {
    Enter("enter"),
    Backspace("backspace"),
    Tab("tab"),
    Escape("escape"),
    Delete("delete"),
    Up("up"),
    Down("down"),
    Left("left"),
    Right("right"),
    Home("home"),
    End("end"),
    PageUp("page_up"),
    PageDown("page_down"),
}

/** Messages received from the server. */
sealed interface ServerMessage {
    data class Welcome(val version: Int, val serverName: String, val os: String) : ServerMessage

    data class State(val volume: Int, val muted: Boolean) : ServerMessage

    /** Reply to [ClientCommand.ClipboardGet]; empty when there is no text. */
    data class Clipboard(val text: String) : ServerMessage

    /** The received file is on disk at [path]. */
    data class FileSaved(val name: String, val path: String) : ServerMessage

    /** The PC started sending a file of [size] bytes called [name]. */
    data class FileSendBegin(val name: String, val size: Long) : ServerMessage

    /** One base64 chunk of the file started by [FileSendBegin]. */
    data class FileSendChunk(val base64: String) : ServerMessage

    /** The PC finished sending the file; the phone keeps what it received. */
    data class FileSendEnd(val name: String) : ServerMessage

    data class Ack(val id: Long) : ServerMessage

    data class Error(val code: String, val message: String, val id: Long?) : ServerMessage

    data class Paired(val token: String) : ServerMessage

    /** A message type this client version does not know. It is ignored. */
    data class Unknown(val type: String) : ServerMessage
}

class ProtocolException(message: String) : Exception(message)

private val json = Json {
    ignoreUnknownKeys = true
    isLenient = false
}

/**
 * Encodes a command as a single JSON text frame.
 *
 * @throws IllegalArgumentException when the command carries invalid values.
 */
fun encode(command: ClientCommand, id: Long? = null): String = buildJsonObject {
    when (command) {
        is ClientCommand.Hello -> {
            require(command.deviceId.isNotBlank()) { "device_id must not be blank" }
            require(command.token.isNotBlank()) { "token must not be blank" }
            put("t", "hello")
            put("ver", PROTOCOL_VERSION)
            put("device_id", command.deviceId)
            put("token", command.token)
        }

        is ClientCommand.Pair -> {
            require(command.deviceId.isNotBlank()) { "device_id must not be blank" }
            require(command.deviceName.isNotBlank()) { "device_name must not be blank" }
            require(command.deviceName.length <= MAX_DEVICE_NAME_LEN) {
                "device_name must be at most $MAX_DEVICE_NAME_LEN characters"
            }
            require(command.code.isNotBlank()) { "code must not be blank" }
            put("t", "pair")
            put("ver", PROTOCOL_VERSION)
            put("device_id", command.deviceId)
            put("device_name", command.deviceName)
            put("code", command.code)
        }

        is ClientCommand.VolumeSet -> {
            require(command.value in 0..100) { "volume must be within 0..100" }
            put("t", "volume_set")
            put("value", command.value)
            putId(id)
        }

        is ClientCommand.Mute -> {
            put("t", "volume_mute")
            put("on", command.on)
            putId(id)
        }

        is ClientCommand.Power -> {
            put("t", "power")
            put("action", command.action.wire)
            putId(id)
        }

        is ClientCommand.MouseMove -> {
            putAxis("dx", command.dx)
            putAxis("dy", command.dy)
            put("t", "mouse_move")
        }

        is ClientCommand.MousePress -> {
            put("t", "mouse_button")
            put("btn", command.button.wire)
            put("act", command.action.wire)
        }

        is ClientCommand.MouseScroll -> {
            put("t", "mouse_scroll")
            putAxis("dx", command.dx)
            putAxis("dy", command.dy)
        }

        ClientCommand.GetState -> {
            put("t", "get_state")
            putId(id)
        }

        ClientCommand.ClipboardGet -> {
            put("t", "clipboard_get")
            putId(id)
        }

        is ClientCommand.ClipboardSet -> {
            require(jsonEscapedLen(command.text) <= MAX_CLIPBOARD_BYTES) {
                "clipboard text must be at most $MAX_CLIPBOARD_BYTES bytes"
            }
            put("t", "clipboard_set")
            put("text", command.text)
            putId(id)
        }

        is ClientCommand.MediaControl -> {
            put("t", "media_key")
            put("key", command.key.wire)
            putId(id)
        }

        is ClientCommand.KeepAwake -> {
            put("t", "keep_awake")
            put("on", command.on)
            putId(id)
        }

        is ClientCommand.KeyboardText -> {
            require(command.text.isNotEmpty()) { "keyboard text must not be empty" }
            require(jsonEscapedLen(command.text) <= MAX_KEYBOARD_BYTES) {
                "keyboard text must be at most $MAX_KEYBOARD_BYTES bytes"
            }
            put("t", "keyboard_text")
            put("text", command.text)
            putId(id)
        }

        is ClientCommand.KeyboardKey -> {
            put("t", "keyboard_key")
            put("key", command.key.wire)
            putId(id)
        }

        is ClientCommand.FileBegin -> {
            require(command.name.isNotEmpty()) { "file name must not be empty" }
            require(command.name.length <= MAX_FILE_NAME_LEN) {
                "file name must be at most $MAX_FILE_NAME_LEN characters"
            }
            require(command.name.none { it.isISOControl() || it == '/' || it == '\\' }) {
                "file name must not contain control characters or path separators"
            }
            require(command.size in 0..MAX_FILE_SIZE) {
                "file size must be within 0..$MAX_FILE_SIZE bytes"
            }
            put("t", "file_begin")
            put("name", command.name)
            put("size", command.size)
            putId(id)
        }

        is ClientCommand.FileChunk -> {
            require(command.base64.length <= MAX_FILE_CHUNK_B64_LEN) {
                "file chunk must be at most $MAX_FILE_CHUNK_B64_LEN base64 characters"
            }
            put("t", "file_chunk")
            put("data", command.base64)
        }

        ClientCommand.FileEnd -> {
            put("t", "file_end")
            putId(id)
        }
    }
}.toString()

private fun JsonObjectBuilder.putAxis(key: String, value: Int) {
    require(value in Short.MIN_VALUE..Short.MAX_VALUE) { "$key must fit into i16" }
    put(key, value)
}

private fun JsonObjectBuilder.putId(id: Long?) {
    if (id != null) {
        require(id in 0..0xFFFF_FFFFL) { "id must fit into u32" }
        put("id", id)
    }
}

/**
 * Decodes a server message.
 *
 * Unknown message types are returned as [ServerMessage.Unknown] so a newer
 * server can add messages without breaking older clients.
 *
 * @throws ProtocolException when the frame is not a valid protocol message.
 */
fun parseServerMessage(text: String): ServerMessage {
    val root = try {
        json.parseToJsonElement(text) as? JsonObject
    } catch (err: Exception) {
        throw ProtocolException("invalid JSON: ${err.message}")
    } ?: throw ProtocolException("message must be a JSON object")

    val type = root.requireString("t")
    return when (type) {
        "welcome" -> ServerMessage.Welcome(
            version = root.requireInt("ver"),
            serverName = root.requireString("server_name"),
            os = root.requireString("os"),
        )

        "state" -> ServerMessage.State(
            volume = root.requireInt("volume", 0..100),
            muted = root.requireBoolean("muted"),
        )

        "ack" -> ServerMessage.Ack(id = root.requireId())

        "error" -> ServerMessage.Error(
            code = root.requireString("code"),
            message = root.requireString("msg"),
            id = root.optionalId(),
        )

        "paired" -> ServerMessage.Paired(token = root.requireString("token"))

        "clipboard" -> ServerMessage.Clipboard(text = root.requireString("text"))

        "file_saved" -> ServerMessage.FileSaved(
            name = root.requireString("name"),
            path = root.requireString("path"),
        )

        "file_send_begin" -> ServerMessage.FileSendBegin(
            name = root.requireString("name"),
            size = root.requireLong("size", 0..MAX_FILE_SIZE),
        )

        "file_send_chunk" -> ServerMessage.FileSendChunk(base64 = root.requireString("data"))

        "file_send_end" -> ServerMessage.FileSendEnd(name = root.requireString("name"))

        else -> ServerMessage.Unknown(type)
    }
}

private fun JsonObject.primitive(key: String): JsonPrimitive? = this[key] as? JsonPrimitive

private fun JsonObject.requireString(key: String): String {
    val value = primitive(key)
    if (value == null || !value.isString) {
        throw ProtocolException("field '$key' must be a string")
    }
    return value.content
}

private fun JsonObject.requireInt(key: String, range: IntRange? = null): Int {
    val value = primitive(key)?.takeIf { !it.isString }?.intOrNull
        ?: throw ProtocolException("field '$key' must be an integer")
    if (range != null && value !in range) {
        throw ProtocolException("field '$key' must be within ${range.first}..${range.last}")
    }
    return value
}

private fun JsonObject.requireLong(key: String, range: LongRange? = null): Long {
    val value = primitive(key)?.takeIf { !it.isString }?.longOrNull
        ?: throw ProtocolException("field '$key' must be an integer")
    if (range != null && value !in range) {
        throw ProtocolException("field '$key' must be within ${range.first}..${range.last}")
    }
    return value
}

private fun JsonObject.requireBoolean(key: String): Boolean {
    val value = primitive(key) ?: throw ProtocolException("field '$key' must be a boolean")
    if (value.isString) {
        throw ProtocolException("field '$key' must be a boolean")
    }
    return when (value.content.lowercase()) {
        "true" -> true
        "false" -> false
        else -> throw ProtocolException("field '$key' must be a boolean")
    }
}

private fun JsonObject.requireId(): Long =
    optionalId() ?: throw ProtocolException("field 'id' is required")

private fun JsonObject.optionalId(): Long? {
    val element = this["id"] ?: return null
    val value = (element as? JsonPrimitive)?.takeIf { !it.isString }?.longOrNull
        ?: throw ProtocolException("field 'id' must be an integer")
    if (value !in 0..0xFFFF_FFFFL) {
        throw ProtocolException("field 'id' must fit into u32")
    }
    return value
}
