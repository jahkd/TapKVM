package org.tapkvm.android

/**
 * Android 17 (API 37) blocks the local network for apps that target it until the user
 * allows Nearby devices (ACCESS_LOCAL_NETWORK). Without it a connection to a box on this
 * network times out and the search for boxes (mDNS) is refused. The internet path
 * (Cloudflare tunnel) is not blocked. Android 16 and older let the app through.
 */
enum class LocalNetwork {
    /** Not needed on this Android, or allowed. */
    Allowed,

    /** Not allowed: the app asks Android, or opens its settings if Android shows no question. */
    Off,
}

/** The Android version that blocks the local network (API 37). */
const val LOCAL_NETWORK_SDK = 37

fun localNetwork(sdk: Int, granted: Boolean): LocalNetwork =
    if (sdk < LOCAL_NETWORK_SDK || granted) LocalNetwork.Allowed else LocalNetwork.Off

/**
 * After a "Don't allow" given twice, Android answers a request at once and shows nothing.
 * An answer this quick means the user saw no question: the app then opens its settings page.
 */
const val NO_QUESTION_MS = 300L

fun sawNoQuestion(granted: Boolean, answeredAfterMs: Long): Boolean = !granted && answeredAfterMs < NO_QUESTION_MS

/** Added to an error while the permission is off. */
/** The hint for a box typed by an internet name: over the internet, only a pairing code adds it (D176). */
const val USE_PAIRING_CODE = "To add a box over the internet, scan its pairing code from the box's admin page."

const val LOCAL_NETWORK_OFF = "Nearby devices is off for TapKVM, so Android blocks the boxes on this network."

/**
 * Whether [address] (host, host:port, [v6]:port) is on the local network as Android 17
 * counts it: private and link-local addresses, `.local`, `.lan` and `.home.arpa` names, and
 * names with no dot. An address on the internet (the Cloudflare tunnel) is not blocked.
 */
fun isLocalAddress(address: String): Boolean {
    val a = address.trim().lowercase()
    val host = when {
        a.startsWith("[") -> a.substringAfter("[").substringBefore("]")
        a.count { it == ':' } == 1 -> a.substringBefore(":")
        else -> a
    }
    if (':' in host) {
        // IPv6: link-local fe80::/10, unique local fc00::/7.
        val first = host.substringBefore(":").ifEmpty { "0" }.toIntOrNull(16) ?: return false
        return first and 0xffc0 == 0xfe80 || first and 0xfe00 == 0xfc00
    }
    val parts = host.split(".")
    val ip = parts.map { it.toIntOrNull() }
    if (parts.size == 4 && ip.all { it != null && it in 0..255 }) {
        val (x, y) = ip[0]!! to ip[1]!!
        return x == 10 || (x == 172 && y in 16..31) || (x == 192 && y == 168) || (x == 169 && y == 254)
    }
    return '.' !in host || host.endsWith(".local") || host.endsWith(".lan") || host.endsWith(".home.arpa")
}
