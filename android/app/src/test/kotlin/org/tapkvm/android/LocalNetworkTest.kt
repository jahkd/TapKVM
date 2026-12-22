package org.tapkvm.android

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Android 17 blocks the local network until the user allows Nearby devices (ACCESS_LOCAL_NETWORK). */
class LocalNetworkTest {
    @Test
    fun onlyAndroid17AndNewerNeedsThePermission() {
        assertEquals(LocalNetwork.Allowed, localNetwork(sdk = 36, granted = false))
        assertEquals(LocalNetwork.Allowed, localNetwork(sdk = 33, granted = false))
        assertEquals(LocalNetwork.Allowed, localNetwork(sdk = 37, granted = true))
        assertEquals(LocalNetwork.Off, localNetwork(sdk = 37, granted = false))
        assertEquals(LocalNetwork.Off, localNetwork(sdk = 38, granted = false))
    }

    @Test
    fun aQuickNoMeansAndroidShowedNoQuestion() {
        assertEquals("denied twice: no dialog, the answer comes at once", true, sawNoQuestion(granted = false, answeredAfterMs = 40))
        assertEquals("the user said no in the dialog", false, sawNoQuestion(granted = false, answeredAfterMs = 2500))
        assertEquals("allowed", false, sawNoQuestion(granted = true, answeredAfterMs = 40))
    }

    @Test
    fun theManifestDeclaresThePermission() {
        val manifest = File("src/main/AndroidManifest.xml").readText()
        assertTrue(manifest.contains("""<uses-permission android:name="android.permission.ACCESS_LOCAL_NETWORK" />"""))
    }

    private val e = FakeEngine()
    private val m = AppModel(e, AtOnce, MapPrefs())

    @Test
    fun whileBlockedAFailureOnThisNetworkSaysWhy() {
        e.signIn = "The box did not answer."
        m.signInLater("10.0.0.5", "rack")
        m.signIn("admin", "pw", "")
        assertEquals("The box did not answer.", (m.sheet as Sheet.SignIn).error)

        m.localNetwork(LocalNetwork.Off)
        m.signIn("admin", "pw", "")
        assertEquals("The box did not answer. $LOCAL_NETWORK_OFF", (m.sheet as Sheet.SignIn).error)

        e.contact = """{"error":"Connection timed out."}"""
        m.add("rack.local")
        assertEquals("Connection timed out. $LOCAL_NETWORK_OFF", (m.sheet as Sheet.Trust).contact!!.exceptionOrNull()!!.message)

        e.boxes = """[{"name":"rack","address":"192.168.1.20:443","signedIn":true,"tunnel":false,"status":"offline"}]"""
        e.open = "No answer from the box."
        m.poll()
        m.open(m.boxes.single())
        assertEquals("No answer from the box. $LOCAL_NETWORK_OFF", m.note)
    }

    @Test
    fun theHintIsASentenceOfItsOwn() {
        m.localNetwork(LocalNetwork.Off)
        e.contact = """{"error":"Could not reach 10.0.0.5:443: error sending request"}"""
        m.add("10.0.0.5:443")
        assertEquals("Could not reach 10.0.0.5:443: error sending request. $LOCAL_NETWORK_OFF", (m.sheet as Sheet.Trust).contact!!.exceptionOrNull()!!.message)
    }

    @Test
    fun aBoxOnTheInternetGetsNoSuchHint() {
        m.localNetwork(LocalNetwork.Off)
        e.contact = """{"error":"Connection timed out."}"""
        m.add("kvm.example.com")
        // No Nearby devices hint for an internet name; the pairing code hint instead (D176).
        assertEquals("Connection timed out. $USE_PAIRING_CODE", (m.sheet as Sheet.Trust).contact!!.exceptionOrNull()!!.message)
    }

    @Test
    fun whichAddressesAreOnThisNetwork() {
        for (a in listOf("10.0.0.5", "10.0.0.5:443", "172.16.4.1", "172.31.0.9:8443", "192.168.1.20", "169.254.3.4", "rack.local", "rack.local:443", "rack.lan", "kvm.home.arpa", "rack", "[fe80::1]:443", "fd12::5", "[fc00::1]")) {
            assertTrue(a, isLocalAddress(a))
        }
        for (a in listOf("kvm.example.com", "8.8.8.8", "172.32.0.1", "192.0.2.5", "[2001:db8::1]:443", "100.64.0.1")) {
            assertEquals(a, false, isLocalAddress(a))
        }
    }

    @Test
    fun theFaultReportSaysWhetherItIsAllowed() {
        m.phone = "Android 17 (API 37), maker model"
        m.localNetwork(LocalNetwork.Off)
        assertEquals("TapKVM test\nAndroid 17 (API 37), maker model\nNearby devices (local network): off", m.diagnostics())
    }

    @Test
    fun allowingItLooksForBoxesAgain() {
        m.localNetwork(LocalNetwork.Off)
        e.calls.clear()
        m.localNetwork(LocalNetwork.Allowed)
        assertTrue(e.calls.contains("refresh"))
        m.localNetwork(LocalNetwork.Allowed)
        assertEquals("no second search when nothing changed", 1, e.calls.count { it == "refresh" })
    }
}
