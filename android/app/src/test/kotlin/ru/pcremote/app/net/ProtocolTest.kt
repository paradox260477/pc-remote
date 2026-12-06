package ru.pcremote.app.net

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows

class ProtocolTest {
    private fun obj(frame: String) = Json.parseToJsonElement(frame).jsonObject

    @Test
    fun `hello carries version, device and token`() {
        val frame = obj(encode(ClientCommand.Hello("device-1", "secret")))
        assertEquals("hello", frame["t"]!!.jsonPrimitive.content)
        assertEquals(PROTOCOL_VERSION, frame["ver"]!!.jsonPrimitive.int)
        assertEquals("device-1", frame["device_id"]!!.jsonPrimitive.content)
        assertEquals("secret", frame["token"]!!.jsonPrimitive.content)
        assertNull(frame["id"])
    }

    @Test
    fun `hello rejects blank fields`() {
        assertThrows<IllegalArgumentException> { encode(ClientCommand.Hello("", "token")) }
        assertThrows<IllegalArgumentException> { encode(ClientCommand.Hello("id", " ")) }
    }

    @Test
    fun `pair carries version, device and code`() {
        val frame = obj(encode(ClientCommand.Pair("device-1", "Pixel 9", "123456")))
        assertEquals("pair", frame["t"]!!.jsonPrimitive.content)
        assertEquals(PROTOCOL_VERSION, frame["ver"]!!.jsonPrimitive.int)
        assertEquals("device-1", frame["device_id"]!!.jsonPrimitive.content)
        assertEquals("Pixel 9", frame["device_name"]!!.jsonPrimitive.content)
        assertEquals("123456", frame["code"]!!.jsonPrimitive.content)
        assertNull(frame["id"])
    }

    @Test
    fun `pair rejects blank fields and long names`() {
        assertThrows<IllegalArgumentException> {
            encode(ClientCommand.Pair("", "Pixel", "123456"))
        }
        assertThrows<IllegalArgumentException> {
            encode(ClientCommand.Pair("device", " ", "123456"))
        }
        assertThrows<IllegalArgumentException> {
            encode(ClientCommand.Pair("device", "x".repeat(65), "123456"))
        }
        assertThrows<IllegalArgumentException> {
            encode(ClientCommand.Pair("device", "Pixel", ""))
        }
    }

    @Test
    fun `volume command includes ack id`() {
        val frame = obj(encode(ClientCommand.VolumeSet(42), id = 7))
        assertEquals("volume_set", frame["t"]!!.jsonPrimitive.content)
        assertEquals(42, frame["value"]!!.jsonPrimitive.int)
        assertEquals(7, frame["id"]!!.jsonPrimitive.int)
    }

    @Test
    fun `volume outside zero to hundred is rejected`() {
        assertThrows<IllegalArgumentException> { encode(ClientCommand.VolumeSet(-1)) }
        assertThrows<IllegalArgumentException> { encode(ClientCommand.VolumeSet(101)) }
    }

    @Test
    fun `mute, power and get_state are encoded`() {
        val mute = obj(encode(ClientCommand.Mute(true), id = 1))
        assertEquals("volume_mute", mute["t"]!!.jsonPrimitive.content)
        assertTrue(mute["on"]!!.jsonPrimitive.content.toBoolean())
        assertEquals(1, mute["id"]!!.jsonPrimitive.int)

        val power = obj(encode(ClientCommand.Power(PowerAction.DisplayOff), id = 2))
        assertEquals("power", power["t"]!!.jsonPrimitive.content)
        assertEquals("display_off", power["action"]!!.jsonPrimitive.content)

        val getState = obj(encode(ClientCommand.GetState, id = 3))
        assertEquals("get_state", getState["t"]!!.jsonPrimitive.content)
        assertEquals(3, getState["id"]!!.jsonPrimitive.int)
    }

    @Test
    fun `mouse commands are encoded without an id`() {
        val move = obj(encode(ClientCommand.MouseMove(7, -3)))
        assertEquals("mouse_move", move["t"]!!.jsonPrimitive.content)
        assertEquals(7, move["dx"]!!.jsonPrimitive.int)
        assertEquals(-3, move["dy"]!!.jsonPrimitive.int)
        assertNull(move["id"])

        val scroll = obj(encode(ClientCommand.MouseScroll(0, 120)))
        assertEquals("mouse_scroll", scroll["t"]!!.jsonPrimitive.content)
        assertEquals(0, scroll["dx"]!!.jsonPrimitive.int)
        assertEquals(120, scroll["dy"]!!.jsonPrimitive.int)
        assertNull(scroll["id"])

        val button = obj(
            encode(ClientCommand.MousePress(MouseButton.Right, MouseAction.Down)),
        )
        assertEquals("mouse_button", button["t"]!!.jsonPrimitive.content)
        assertEquals("right", button["btn"]!!.jsonPrimitive.content)
        assertEquals("down", button["act"]!!.jsonPrimitive.content)
        assertNull(button["id"])
    }

    @Test
    fun `mouse deltas outside i16 are rejected`() {
        assertThrows<IllegalArgumentException> { encode(ClientCommand.MouseMove(40_000, 0)) }
        assertThrows<IllegalArgumentException> { encode(ClientCommand.MouseScroll(0, -40_000)) }
    }

    @Test
    fun `welcome is parsed`() {
        val message = parseServerMessage(
            """{"t":"welcome","ver":1,"server_name":"HOME-PC","os":"windows"}""",
        )
        assertEquals(ServerMessage.Welcome(1, "HOME-PC", "windows"), message)
    }

    @Test
    fun `state is parsed`() {
        val message = parseServerMessage("""{"t":"state","volume":55,"muted":true}""")
        assertEquals(ServerMessage.State(55, true), message)
    }

    @Test
    fun `state volume outside range is rejected`() {
        assertThrows<ProtocolException> {
            parseServerMessage("""{"t":"state","volume":101,"muted":false}""")
        }
        assertThrows<ProtocolException> {
            parseServerMessage("""{"t":"state","volume":50}""")
        }
    }

    @Test
    fun `ack and error carry ids`() {
        assertEquals(ServerMessage.Ack(9), parseServerMessage("""{"t":"ack","id":9}"""))

        val error = parseServerMessage(
            """{"t":"error","code":"platform_error","msg":"audio failed","id":12}""",
        )
        assertEquals(ServerMessage.Error("platform_error", "audio failed", 12), error)

        val broadcast = parseServerMessage(
            """{"t":"error","code":"bad_request","msg":"unknown command"}""",
        )
        assertEquals(ServerMessage.Error("bad_request", "unknown command", null), broadcast)
    }

    @Test
    fun `unknown message types are preserved`() {
        val message = parseServerMessage("""{"t":"future_thing","payload":1}""")
        assertEquals(ServerMessage.Unknown("future_thing"), message)
    }

    @Test
    fun `invalid json and missing fields are rejected`() {
        assertThrows<ProtocolException> { parseServerMessage("not json") }
        assertThrows<ProtocolException> { parseServerMessage("[]") }
        assertThrows<ProtocolException> { parseServerMessage("""{"t":"state","volume":10}""") }
        assertThrows<ProtocolException> { parseServerMessage("""{"volume":10}""") }
    }

    @Test
    fun `error message field must be a string`() {
        assertThrows<ProtocolException> {
            parseServerMessage("""{"t":"error","code":"internal","msg":5}""")
        }
    }

    @Test
    fun `boolean flags must not be strings`() {
        assertThrows<ProtocolException> {
            parseServerMessage("""{"t":"state","volume":10,"muted":"false"}""")
        }
    }

    @Test
    fun `paired token is parsed`() {
        val message = parseServerMessage("""{"t":"paired","token":"abc"}""")
        assertEquals(ServerMessage.Paired("abc"), message)
        assertFalse(message is ServerMessage.Unknown)
    }
}
