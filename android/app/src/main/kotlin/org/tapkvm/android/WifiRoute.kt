package org.tapkvm.android

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.util.Log

/** The phone's main network, as the route rule sees it. */
enum class Transport { Wifi, Mobile, Vpn, Other, None }

/**
 * Whether the app sends its traffic over Wi-Fi itself. Samsung's "Switch to mobile data"
 * (and Android's own) can make mobile data the main network while Wi-Fi stays connected,
 * for a weak Wi-Fi or one without internet. The boxes on the Wi-Fi are then out of
 * reach. A VPN as the main network is never gone around.
 */
fun useWifi(wifiUp: Boolean, main: Transport, captive: Boolean = false): Boolean = wifiUp && main == Transport.Mobile && !captive

/**
 * Follows Wi-Fi and the main network, and binds the app to the Wi-Fi while [useWifi] says
 * so (all its sockets, the Rust engine's too, and its DNS). [changed] gets a line for the
 * diagnostics on each change.
 */
class WifiRoute(ctx: Context, private val changed: (String) -> Unit) {
    private val cm = ctx.getSystemService(ConnectivityManager::class.java)
    private val lock = Any()
    private var wifi: Network? = null
    /** The Wi-Fi asks for a sign-in page (a hotel): it is not used for the boxes (D177). */
    private var captive = false
    private var main = Transport.None
    private var bound: Network? = null

    private val wifiWatch = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(n: Network) = update { wifi = n }
        override fun onCapabilitiesChanged(n: Network, c: NetworkCapabilities) = update {
            if (wifi == n) captive = c.hasCapability(NetworkCapabilities.NET_CAPABILITY_CAPTIVE_PORTAL)
        }
        override fun onLost(n: Network) = update {
            if (wifi == n) {
                wifi = null
                captive = false
            }
        }
    }

    private val mainWatch = object : ConnectivityManager.NetworkCallback() {
        override fun onCapabilitiesChanged(n: Network, c: NetworkCapabilities) = update { main = transport(c) }
        override fun onLost(n: Network) = update { main = Transport.None }
    }

    fun start() {
        val wifiOnly = NetworkRequest.Builder().addTransportType(NetworkCapabilities.TRANSPORT_WIFI).build()
        try {
            cm.registerNetworkCallback(wifiOnly, wifiWatch)
            cm.registerDefaultNetworkCallback(mainWatch)
        } catch (e: RuntimeException) {
            Log.w("TapKVM", "network watch: $e")
        }
    }

    fun stop() {
        try {
            cm.unregisterNetworkCallback(wifiWatch)
            cm.unregisterNetworkCallback(mainWatch)
        } catch (e: RuntimeException) {
            Log.w("TapKVM", "network watch: $e")
        }
        synchronized(lock) {
            if (bound != null) cm.bindProcessToNetwork(null)
            bound = null
        }
    }

    private fun update(change: () -> Unit) {
        val line = synchronized(lock) {
            change()
            val want = if (useWifi(wifi != null, main, captive)) wifi else null
            if (want != bound) {
                cm.bindProcessToNetwork(want)
                bound = want
            }
            when {
                bound != null -> "Network: Wi-Fi used for the boxes (mobile data is the main network)"
                else -> "Network: ${main.name.lowercase()} is the main network" + if (wifi != null) ", Wi-Fi connected" else ""
            }
        }
        changed(line)
    }

    private fun transport(c: NetworkCapabilities): Transport = when {
        c.hasTransport(NetworkCapabilities.TRANSPORT_VPN) -> Transport.Vpn
        c.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> Transport.Wifi
        c.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> Transport.Mobile
        else -> Transport.Other
    }
}
