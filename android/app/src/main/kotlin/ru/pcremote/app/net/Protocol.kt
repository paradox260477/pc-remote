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

/** Messages received from the server. */
sealed interface ServerMessage {
    data class Welcome(val version: Int, val serverName: String, val os: String) : ServerMessage

    data class State(val volume: Int, val muted: Boolean) : ServerMessage

    /** Reply to [ClientCommand.ClipboardGet]; empty when there is no text. */
    data class Clipboard(val text: String) : ServerMessage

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
