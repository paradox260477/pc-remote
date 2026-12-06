package ru.pcremote.app.net

import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.tls.HandshakeCertificates
import okhttp3.tls.HeldCertificate
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import java.io.IOException

class TlsPinningTest {
    private val welcome = """{"t":"welcome","ver":1,"server_name":"PINNED","os":"windows"}"""

    private fun startServer(cert: HeldCertificate): MockWebServer {
        val server = MockWebServer()
        val certificates = HandshakeCertificates.Builder().heldCertificate(cert).build()
        server.useHttps(certificates.sslSocketFactory(), false)
        repeat(2) {
            server.enqueue(
                MockResponse().withWebSocketUpgrade(
                    object : WebSocketListener() {
                        override fun onOpen(webSocket: WebSocket, response: Response) {
                            webSocket.send(welcome)
                        }
                    },
                ),
            )
        }
        server.start()
        return server
    }

    @Test
    fun `matching fingerprint connects and a different certificate is rejected`() = runBlocking {
        val cert = HeldCertificate.Builder().addSubjectAlternativeName("localhost").build()
        val server = startServer(cert)
        val fingerprint = certificateFingerprint(cert.certificate)

        val good = RemoteClient(pinnedHttpClient(fingerprint))
        try {
            good.connect(
                ConnectionConfig(server.hostName, server.port, "token", fingerprint),
                "device-1",
            )
            val connected = withTimeout(5_000) {
                good.state.first { it is ConnectionState.Connected }
            } as ConnectionState.Connected
            assertEquals("PINNED", connected.serverName)
        } finally {
            good.disconnect()
        }

        val other = HeldCertificate.Builder().addSubjectAlternativeName("localhost").build()
        val wrong = RemoteClient(pinnedHttpClient(certificateFingerprint(other.certificate)))
        try {
            wrong.connect(
                ConnectionConfig(server.hostName, server.port, "token", fingerprint),
                "device-1",
            )
            val failed = withTimeout(5_000) {
                wrong.state.first { it is ConnectionState.Failed }
            } as ConnectionState.Failed
            assertEquals(ConnectionFailure.Certificate, failed.reason)
        } finally {
            wrong.disconnect()
            try {
                server.shutdown()
            } catch (_: IOException) {
                // The TLS failure already closed the socket.
            }
        }
    }
}