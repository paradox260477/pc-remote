package ru.pcremote.app.net

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.net.wifi.WifiManager
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.callbackFlow

/** DNS-SD service type advertised by the server. */
const val MDNS_SERVICE_TYPE = "_pcremote._tcp."

/** A server found on the local network. */
data class DiscoveredServer(
    val name: String,
    val host: String,
    val port: Int,
    /** SHA-256 of the server certificate from the TXT record, if present. */
    val fingerprint: String,
)

/** Emitted while the mDNS browser is running. */
sealed interface DiscoveryUpdate {
    data class Servers(val servers: List<DiscoveredServer>) : DiscoveryUpdate

    /** DNS-SD is unavailable on this device or failed to start. */
    data object Unavailable : DiscoveryUpdate
}

/**
 * Finds PC Remote servers advertised over mDNS.
 *
 * The flow keeps a multicast lock and the DNS-SD discovery alive until the
 * collector is cancelled, then both are released.
 */
class MdnsDiscovery(private val context: Context) {

    fun discover(): Flow<DiscoveryUpdate> = callbackFlow {
        val nsd = context.applicationContext.getSystemService(NsdManager::class.java)
        if (nsd == null) {
            trySend(DiscoveryUpdate.Unavailable)
            close()
            return@callbackFlow
        }
        val wifi = context.applicationContext.getSystemService(WifiManager::class.java)
        val lock = wifi?.createMulticastLock("pcremote-discovery")?.apply {
            setReferenceCounted(false)
            acquire()
        }

        // Service name -> server, so repeated announcements do not duplicate.
        val found = LinkedHashMap<String, DiscoveredServer>()
        val resolving = HashSet<String>()

        fun publish() {
            trySend(DiscoveryUpdate.Servers(found.values.toList()))
        }

        val listener = object : NsdManager.DiscoveryListener {
            override fun onDiscoveryStarted(serviceType: String) = Unit

            override fun onDiscoveryStopped(serviceType: String) = Unit

            override fun onStartDiscoveryFailed(serviceType: String, errorCode: Int) {
                trySend(DiscoveryUpdate.Unavailable)
                close()
            }

            override fun onStopDiscoveryFailed(serviceType: String, errorCode: Int) = Unit

            override fun onServiceFound(info: NsdServiceInfo) {
                if (!info.serviceType.startsWith(MDNS_SERVICE_TYPE)) return
                val key = info.serviceName ?: return
                if (!resolving.add(key)) return
                @Suppress("DEPRECATION") // The callback API needs API 34.
                nsd.resolveService(
                    info,
                    object : NsdManager.ResolveListener {
                        override fun onResolveFailed(serviceInfo: NsdServiceInfo?, errorCode: Int) {
                            resolving.remove(key)
                        }

                        override fun onServiceResolved(serviceInfo: NsdServiceInfo) {
                            resolving.remove(key)
                            val server = serviceInfo.toServer() ?: return
                            found[server.name] = server
                            publish()
                        }
                    },
                )
            }

            override fun onServiceLost(info: NsdServiceInfo) {
                val key = info.serviceName ?: return
                if (found.remove(key) != null) publish()
            }
        }

        nsd.discoverServices(MDNS_SERVICE_TYPE, NsdManager.PROTOCOL_DNS_SD, listener)
        publish()

        awaitClose {
            runCatching { nsd.stopServiceDiscovery(listener) }
            lock?.release()
        }
    }
}

@Suppress("DEPRECATION") // NsdServiceInfo.host was replaced by hostAddresses in API 34.
private fun NsdServiceInfo.toServer(): DiscoveredServer? {
    // Only the LAN IPv4 is advertised; an IPv6 literal would need brackets in
    // the URL and a loopback address is useless on the phone.
    val address = host?.hostAddress ?: return null
    if (address.isEmpty() || address.contains(':') || address.startsWith("127.")) return null
    if (port !in 1..65535) return null

    val fingerprint = attributes["fp"]
        ?.let { String(it, Charsets.UTF_8) }
        ?.let(::normalizeFingerprint)
        .orEmpty()

    return DiscoveredServer(
        name = serviceName.orEmpty().ifEmpty { address },
        host = address,
        port = port,
        fingerprint = fingerprint,
    )
}
