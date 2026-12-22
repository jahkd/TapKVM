package org.tapkvm.android

import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * Samsung's "Switch to mobile data" (and Android's own) can make mobile data the main
 * network while Wi-Fi stays connected. The app's connections then leave over mobile data
 * and never reach a box on the Wi-Fi. While that is so, the app uses the Wi-Fi.
 */
class WifiRouteTest {
    @Test
    fun wifiIsUsedWhenMobileDataTookOver() {
        assertEquals(true, useWifi(wifiUp = true, main = Transport.Mobile))
    }

    @Test
    fun otherwiseThePhoneChooses() {
        assertEquals("Wi-Fi is already the main network", false, useWifi(wifiUp = true, main = Transport.Wifi))
        assertEquals("no Wi-Fi: mobile data and the tunnel", false, useWifi(wifiUp = false, main = Transport.Mobile))
        assertEquals("a VPN is never gone around", false, useWifi(wifiUp = true, main = Transport.Vpn))
        assertEquals("Ethernet or another network", false, useWifi(wifiUp = true, main = Transport.Other))
        // A hotel Wi-Fi behind a sign-in page: the tunnel needs the internet of mobile data (D177).
        assertEquals("a captive portal Wi-Fi", false, useWifi(wifiUp = true, main = Transport.Mobile, captive = true))
        assertEquals("no main network", false, useWifi(wifiUp = true, main = Transport.None))
    }
}
