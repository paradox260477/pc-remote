package ru.pcremote.app.net

import okhttp3.OkHttpClient
import java.security.MessageDigest
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import java.util.concurrent.TimeUnit
import javax.net.ssl.SSLContext
import javax.net.ssl.X509TrustManager

private const val HEX = "0123456789abcdef"

/** Normalizes a fingerprint: drops separators and lowercases the hex. */
fun normalizeFingerprint(raw: String): String = raw
    .filter { !it.isWhitespace() && it != ':' }
    .lowercase()

/** Whether [value] is a 64-character lowercase hex SHA-256 fingerprint. */
fun isFingerprint(value: String): Boolean {
    val normalized = normalizeFingerprint(value)
    return normalized.length == 64 && normalized.all { it in HEX }
}

/** Lowercase hex SHA-256 of a certificate's DER encoding. */
fun certificateFingerprint(certificate: X509Certificate): String =
    MessageDigest.getInstance("SHA-256")
        .digest(certificate.encoded)
        .joinToString(separator = "") { byte -> "%02x".format(byte) }

/**
 * Trusts exactly the certificate whose SHA-256 matches [fingerprint].
 *
 * The server uses a self-signed certificate, so the chain is not validated;
 * pinning the exact certificate is stronger than a CA check for this use case.
 */
private class PinnedTrustManager(private val fingerprint: String) : X509TrustManager {
    override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) {
        throw CertificateException("client certificates are not used")
    }

    override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
        val leaf = chain?.firstOrNull()
            ?: throw CertificateException("server sent no certificates")
        if (certificateFingerprint(leaf) != fingerprint) {
            throw CertificateException("server certificate does not match the pinned fingerprint")
        }
    }

    override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
}

/**
 * Keeps one pinned [OkHttpClient] per fingerprint.
 *
 * Building a client creates an SSL context, a trust manager and thread pools;
 * doing that on every reconnect leaks dispatchers and threads. Fingerprints
 * change only when the phone is paired again, so a single cached entry is
 * enough. Replacing it shuts the previous client down.
 */
internal class PinnedClientCache(
    private val factory: (String) -> OkHttpClient = ::pinnedHttpClient,
) {
    private var entry: Pair<String, OkHttpClient>? = null

    @Synchronized
    fun get(fingerprint: String): OkHttpClient {
        val normalized = normalizeFingerprint(fingerprint)
        entry?.takeIf { it.first == normalized }?.let { return it.second }

        entry?.second?.let { previous ->
            previous.dispatcher.executorService.shutdown()
            previous.connectionPool.evictAll()
        }
        return factory(normalized).also { entry = normalized to it }
    }
}

/**
 * HTTP client that only accepts the server certificate pinned by [fingerprint].
 *
 * Hostname verification is disabled deliberately: the certificate is
 * self-signed and may not list the current LAN IP, while the pinned
 * fingerprint already authenticates the exact certificate.
 */
fun pinnedHttpClient(fingerprint: String): OkHttpClient {
    val normalized = normalizeFingerprint(fingerprint)
    require(isFingerprint(normalized)) { "invalid certificate fingerprint" }

    val trustManager = PinnedTrustManager(normalized)
    val sslContext = SSLContext.getInstance("TLS")
    sslContext.init(null, arrayOf(trustManager), null)

    return OkHttpClient.Builder()
        .connectTimeout(5, TimeUnit.SECONDS)
        .readTimeout(0, TimeUnit.MILLISECONDS)
        .pingInterval(10, TimeUnit.SECONDS)
        .retryOnConnectionFailure(true)
        .sslSocketFactory(sslContext.socketFactory, trustManager)
        .hostnameVerifier { _, _ -> true }
        .build()
}