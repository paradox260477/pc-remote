package ru.pcremote.app.net

import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import javax.net.ssl.SSLException

/**
 * WebSocket client for the PC Remote protocol.
 *
 * The class is intentionally free of Android dependencies so it can be tested
 * on the JVM with MockWebServer. Callbacks arrive on OkHttp threads; state is
 * published through thread-safe flows.
 *
 * Tokens are never logged.
 */
class RemoteClient(
    /** Test hook: a plain client instead of one pinned to the fingerprint. */
    private val httpClient: OkHttpClient? = null,
) {
    private val _state = MutableStateFlow<ConnectionState>(ConnectionState.Disconnected)
    val state: StateFlow<ConnectionState> = _state.asStateFlow()

    private val _events = MutableSharedFlow<ServerMessage>(
        extraBufferCapacity = 64,
        onBufferOverflow = BufferOverflow.DROP_OLDEST,
    )
    val events: SharedFlow<ServerMessage> = _events.asSharedFlow()

    private val lock = Any()
    private var socket: WebSocket? = null
    private var nextId: Long = 0

    /** Reused between reconnects: building a pinned client is not free. */
    private val pinnedClients = PinnedClientCache()

    /** Incremented on every connect/disconnect so stale callbacks are ignored. */
    @Volatile
    private var generation: Int = 0

    /**
     * Opens a WSS connection and sends `hello` once the socket is ready.
     *
     * Any previous socket is cancelled. [deviceId] must be a stable UUID; the
     * token and pinned fingerprint come from [ConnectionConfig].
     */
    fun connect(config: ConnectionConfig, deviceId: String) {
        open(config, deviceId, Auth.Hello(config.token.trim()))
    }

    /**
     * Opens a WSS connection and redeems the one-time `pair` code.
     *
     * The permanent token arrives in [ServerMessage.Paired]; the caller must
     * store it and use [connect] afterwards.
     */
    fun pair(config: ConnectionConfig, deviceId: String, deviceName: String) {
        open(config, deviceId, Auth.Pair(config.pairingCode.trim(), deviceName.trim()))
    }

    private fun open(config: ConnectionConfig, deviceId: String, auth: Auth) {
        val url = try {
            config.url()
        } catch (err: IllegalArgumentException) {
            _state.value = ConnectionState.Failed(
                ConnectionFailure.InvalidAddress(err.message ?: "invalid address"),
            )
            return
        }

        val request = try {
            Request.Builder().url(url).build()
        } catch (err: IllegalArgumentException) {
            _state.value = ConnectionState.Failed(
                ConnectionFailure.InvalidAddress(err.message ?: "invalid address"),
            )
            return
        }

        val client = httpClient ?: try {
            pinnedClients.get(config.fingerprint)
        } catch (_: IllegalArgumentException) {
            _state.value = ConnectionState.Failed(ConnectionFailure.MissingFingerprint)
            return
        }

        val gen = synchronized(lock) {
            generation += 1
            generation
        }
        val previous = synchronized(lock) {
            socket.also { socket = null }
        }
        previous?.cancel()

        _state.value = ConnectionState.Connecting
        val created = client.newWebSocket(
            request,
            Listener(gen, deviceId.trim(), auth),
        )
        synchronized(lock) { socket = created }
    }

    /** Sends a command, assigning a fresh `id` when the command expects an ack. */
    fun send(command: ClientCommand): Long? {
        val ws = synchronized(lock) { socket } ?: return null
        val id = if (command.expectsAck) {
            synchronized(lock) { ++nextId }
        } else {
            null
        }
        val frame = try {
            encode(command, id)
        } catch (_: IllegalArgumentException) {
            return null
        }
        return if (ws.send(frame)) id else null
    }

    /**
     * Sends one file chunk. Chunks carry no `id`, so [send] cannot report
     * whether they went out; this returns the socket's answer instead.
     */
    fun sendChunk(base64: String): Boolean {
        val ws = synchronized(lock) { socket } ?: return false
        val frame = try {
            encode(ClientCommand.FileChunk(base64))
        } catch (_: IllegalArgumentException) {
            return false
        }
        return ws.send(frame)
    }

    /** Closes the socket if any and resets the state to [ConnectionState.Disconnected]. */
    fun disconnect() {
        val ws = synchronized(lock) {
            generation += 1
            socket.also { socket = null }
        }
        ws?.close(CLOSE_NORMAL, "client disconnect")
        _state.value = ConnectionState.Disconnected
    }

    private inner class Listener(
        private val gen: Int,
        private val deviceId: String,
        private val auth: Auth,
    ) : WebSocketListener() {
        private val isCurrent: Boolean
            get() = gen == generation

        override fun onOpen(webSocket: WebSocket, response: Response) {
            if (!isCurrent) return
            val frame = when (auth) {
                is Auth.Hello -> encode(ClientCommand.Hello(deviceId, auth.token))
                is Auth.Pair -> encode(
                    ClientCommand.Pair(deviceId, auth.deviceName, auth.code),
                )
            }
            webSocket.send(frame)
        }

        override fun onMessage(webSocket: WebSocket, text: String) {
            if (!isCurrent) return
            val message = try {
                parseServerMessage(text)
            } catch (err: ProtocolException) {
                fail(ConnectionFailure.Protocol(err.message ?: "invalid message"), webSocket)
                return
            }

            if (message is ServerMessage.Welcome && message.version != PROTOCOL_VERSION) {
                fail(ConnectionFailure.UnsupportedVersion, webSocket)
                return
            }
            if (message is ServerMessage.Error && message.id == null && message.isFatal) {
                fail(
                    when (message.code) {
                        "unauthorized" -> if (auth is Auth.Pair) {
                            ConnectionFailure.PairingRejected
                        } else {
                            ConnectionFailure.Unauthorized
                        }
                        "unsupported_version" -> ConnectionFailure.UnsupportedVersion
                        else -> ConnectionFailure.Server(message.code, message.message)
                    },
                    webSocket,
                )
                return
            }
            if (message is ServerMessage.Welcome) {
                _state.value = ConnectionState.Connected(message.serverName, message.os)
            }
            _events.tryEmit(message)
        }

        override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
            webSocket.close(CLOSE_NORMAL, null)
        }

        override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
            if (!isCurrent) return
            clearSocket(webSocket)
            if (_state.value !is ConnectionState.Failed) {
                _state.value = ConnectionState.Failed(failureForCloseCode(code))
            }
        }

        override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
            if (!isCurrent) return
            clearSocket(webSocket)
            if (_state.value !is ConnectionState.Failed) {
                val reason = if (t is SSLException) {
                    ConnectionFailure.Certificate
                } else {
                    ConnectionFailure.Network
                }
                _state.value = ConnectionState.Failed(reason)
            }
        }

        private fun fail(reason: ConnectionFailure, webSocket: WebSocket) {
            if (!isCurrent) return
            _state.value = ConnectionState.Failed(reason)
            clearSocket(webSocket)
            webSocket.close(CLOSE_NORMAL, "protocol error")
        }
    }

    private fun clearSocket(webSocket: WebSocket) {
        synchronized(lock) {
            if (socket === webSocket) {
                socket = null
            }
        }
    }

    private sealed interface Auth {
        data class Hello(val token: String) : Auth

        data class Pair(val code: String, val deviceName: String) : Auth
    }

    companion object {
        private const val CLOSE_NORMAL = 1000
    }
}

private val ClientCommand.expectsAck: Boolean
    get() = this !is ClientCommand.Hello && !isMouse && !isBulk

/** Chunks are high-rate traffic: no ack id, and their own server budget. */
private val ClientCommand.isBulk: Boolean
    get() = this is ClientCommand.FileChunk

private val ClientCommand.isMouse: Boolean
    get() = this is ClientCommand.MouseMove ||
        this is ClientCommand.MousePress ||
        this is ClientCommand.MouseScroll

/** Errors that terminate the connection even without an ack id. */
private val ServerMessage.Error.isFatal: Boolean
    get() = code == "unauthorized" || code == "unsupported_version"
