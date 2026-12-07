package ru.pcremote.app.net

import app.cash.turbine.test
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.OkHttpClient
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNotNull
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import java.io.IOException

class RemoteClientTest {
    private val welcome = """{"t":"welcome","ver":1,"server_name":"TEST-PC","os":"windows"}"""
    private val state = """{"t":"state","volume":37,"muted":false}"""

    private fun obj(frame: String) = Json.parseToJsonElement(frame).jsonObject

    @Test
    fun `connects, authenticates and publishes state`() = runBlocking {
        val server = MockWebServer()
        val received = Channel<String>(Channel.UNLIMITED)
        server.enqueue(
            MockResponse().withWebSocketUpgrade(
                object : WebSocketListener() {
                    override fun onOpen(webSocket: WebSocket, response: Response) {
                        webSocket.send(welcome)
                        webSocket.send(state)
                    }

                    override fun onMessage(webSocket: WebSocket, text: String) {
                        received.trySend(text)
                    }
                },
            ),
        )
        server.start()
        val client = RemoteClient(OkHttpClient())

        try {
            client.events.test {
                client.connect(
                    ConnectionConfig(
                        server.hostName,
                        server.port,
                        "dev-token",
                        secure = false,
                    ),
                    "device-1",
                )

                val welcomeMessage = awaitItem()
                assertTrue(welcomeMessage is ServerMessage.Welcome)
                assertEquals(ServerMessage.State(37, false), awaitItem())

                val hello = withTimeout(5_000) { received.receive() }
                val helloFrame = obj(hello)
                assertEquals("hello", helloFrame["t"]!!.jsonPrimitive.content)
                assertEquals("device-1", helloFrame["device_id"]!!.jsonPrimitive.content)
                assertEquals("dev-token", helloFrame["token"]!!.jsonPrimitive.content)

                val connected = withTimeout(5_000) {
                    client.state.first { it is ConnectionState.Connected }
                } as ConnectionState.Connected
                assertEquals("TEST-PC", connected.serverName)
                cancelAndIgnoreRemainingEvents()
            }
        } finally {
            client.disconnect()
            server.shutdownQuietly()
        }
    }

    @Test
    fun `commands are sent with ack ids`() = runBlocking {
        val server = MockWebServer()
        val received = Channel<String>(Channel.UNLIMITED)
        server.enqueue(
            MockResponse().withWebSocketUpgrade(
                object : WebSocketListener() {
                    override fun onOpen(webSocket: WebSocket, response: Response) {
                        webSocket.send(welcome)
                        webSocket.send(state)
                    }

                    override fun onMessage(webSocket: WebSocket, text: String) {
                        received.trySend(text)
                    }
                },
            ),
        )
        server.start()
        val client = RemoteClient(OkHttpClient())

        try {
            client.events.test {
                client.connect(
                    ConnectionConfig(
                        server.hostName,
                        server.port,
                        "dev-token",
                        secure = false,
                    ),
                    "device-1",
                )
                awaitItem()
                awaitItem()

                withTimeout(5_000) { received.receive() } // hello

                val volumeId = requireNotNull(client.send(ClientCommand.VolumeSet(63)))
                val volumeFrame = obj(withTimeout(5_000) { received.receive() })
                assertEquals("volume_set", volumeFrame["t"]!!.jsonPrimitive.content)
                assertEquals(63, volumeFrame["value"]!!.jsonPrimitive.int)
                assertEquals(volumeId, volumeFrame["id"]!!.jsonPrimitive.int.toLong())

                val muteId = requireNotNull(client.send(ClientCommand.Mute(true)))
                val muteFrame = obj(withTimeout(5_000) { received.receive() })
                assertEquals("volume_mute", muteFrame["t"]!!.jsonPrimitive.content)
                assertEquals("true", muteFrame["on"]!!.jsonPrimitive.content)
                assertEquals(muteId, muteFrame["id"]!!.jsonPrimitive.int.toLong())

                assertNull(client.send(ClientCommand.MouseMove(5, -2)))
                val moveFrame = obj(withTimeout(5_000) { received.receive() })
                assertEquals("mouse_move", moveFrame["t"]!!.jsonPrimitive.content)
                assertEquals(5, moveFrame["dx"]!!.jsonPrimitive.int)
                assertEquals(-2, moveFrame["dy"]!!.jsonPrimitive.int)
                assertNull(moveFrame["id"])

                assertNull(client.send(ClientCommand.MouseScroll(0, 120)))
                val scrollFrame = obj(withTimeout(5_000) { received.receive() })
                assertEquals("mouse_scroll", scrollFrame["t"]!!.jsonPrimitive.content)
                assertEquals(120, scrollFrame["dy"]!!.jsonPrimitive.int)
                assertNull(scrollFrame["id"])

                client.send(ClientCommand.Power(PowerAction.Sleep))
                val powerFrame = obj(withTimeout(5_000) { received.receive() })
                assertEquals("power", powerFrame["t"]!!.jsonPrimitive.content)
                assertEquals("sleep", powerFrame["action"]!!.jsonPrimitive.content)
                assertNotNull(powerFrame["id"])

                cancelAndIgnoreRemainingEvents()
            }
        } finally {
            client.disconnect()
            server.shutdownQuietly()
        }
    }

    @Test
    fun `unauthorized close code is reported`() = runBlocking {
        val server = MockWebServer()
        server.enqueue(
            MockResponse().withWebSocketUpgrade(
                object : WebSocketListener() {
                    override fun onOpen(webSocket: WebSocket, response: Response) {
                        webSocket.close(4401, "unauthorized")
                    }
                },
            ),
        )
        server.start()
        val client = RemoteClient(OkHttpClient())

        try {
            client.connect(
                ConnectionConfig(
                    server.hostName,
                    server.port,
                    "wrong-token",
                    secure = false,
                ),
                "device-1",
            )
            val failed = withTimeout(5_000) {
                client.state.first { it is ConnectionState.Failed }
            } as ConnectionState.Failed
            assertEquals(ConnectionFailure.Unauthorized, failed.reason)
        } finally {
            client.disconnect()
            server.shutdownQuietly()
        }
    }

    @Test
    fun `malformed welcome is a protocol error`() = runBlocking {
        val server = MockWebServer()
        server.enqueue(
            MockResponse().withWebSocketUpgrade(
                object : WebSocketListener() {
                    override fun onOpen(webSocket: WebSocket, response: Response) {
                        webSocket.send("""{"t":"welcome","ver":1}""")
                    }
                },
            ),
        )
        server.start()
        val client = RemoteClient(OkHttpClient())

        try {
            client.connect(
                ConnectionConfig(
                    server.hostName,
                    server.port,
                    "dev-token",
                    secure = false,
                ),
                "device-1",
            )
            val failed = withTimeout(5_000) {
                client.state.first { it is ConnectionState.Failed }
            } as ConnectionState.Failed
            assertTrue(failed.reason is ConnectionFailure.Protocol)
        } finally {
            client.disconnect()
            server.shutdownQuietly()
        }
    }

    @Test
    fun `an invalid host is a failure, not an uncaught exception`() = runBlocking {
        val client = RemoteClient(OkHttpClient())
        try {
            client.connect(
                ConnectionConfig("bad host", 47800, "token", secure = false),
                "device-1",
            )
            val failed = withTimeout(5_000) {
                client.state.first { it is ConnectionState.Failed }
            } as ConnectionState.Failed
            assertTrue(failed.reason is ConnectionFailure.InvalidAddress)
        } finally {
            client.disconnect()
        }
    }

    /**
     * MockWebServer waits up to five seconds for the WebSocket queue to drain.
     * A client-initiated close can outlast that grace period, which turns a
     * successful test into a teardown failure.
     */
    private fun MockWebServer.shutdownQuietly() {
        try {
            shutdown()
        } catch (_: IOException) {
            // The test assertions already ran; the socket is closed anyway.
        }
    }
}
