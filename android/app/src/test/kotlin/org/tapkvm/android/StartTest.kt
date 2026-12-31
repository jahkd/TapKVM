package org.tapkvm.android

import java.time.LocalDateTime
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The default box, the start after boot and kiosk mode (D232), and the typed pairing code. */
class StartTest {
    private val e = FakeEngine()
    private val prefs = MapPrefs()
    private val m = AppModel(e, AtOnce, prefs)
    private val id = "ab".repeat(32)

    private fun boxes(address: String = "192.0.2.5:443", signedIn: Boolean = true) {
        e.boxes = """[{"name":"rack","address":"$address","signedIn":$signedIn,"tunnel":false,"status":"online","id":"$id"},
            {"name":"den","address":"192.0.2.6:443","signedIn":true,"tunnel":false,"status":"online","id":"${"cd".repeat(32)}"}]"""
        m.poll()
    }

    @Test
    fun theDefaultBoxOpensFullScreenWithoutControl() {
        boxes()
        m.openDefault()
        assertEquals("no default box: the list", Screen.Boxes, m.screen)
        m.chooseDefault(m.boxes[0])
        assertEquals("rack", m.defaultBox?.name)
        m.openDefault()
        assertEquals(Screen.Viewer("192.0.2.5:443", "rack"), m.screen)
        assertTrue(m.fullScreen)
        assertFalse("it only shows the box", e.calls.any { it.startsWith("control") })
    }

    @Test
    fun theDefaultBoxStaysWhenItsAddressChanges() {
        boxes()
        m.chooseDefault(m.boxes[0])
        boxes(address = "192.0.2.99:443")
        m.openDefault()
        assertEquals(Screen.Viewer("192.0.2.99:443", "rack"), m.screen)
    }

    @Test
    fun aRemovedBoxIsNoDefaultBox() {
        boxes()
        m.chooseDefault(m.boxes[0])
        m.askRemove(m.boxes[0])
        m.remove()
        assertNull(m.defaultBox)
        assertEquals("", prefs.map[DEFAULT_BOX])
        m.chooseDefault(m.boxes[1])
        m.chooseDefault(null)
        assertNull(m.defaultBox)
    }

    @Test
    fun aDefaultBoxWithoutASignInAsksForIt() {
        boxes()
        m.chooseDefault(m.boxes[0])
        boxes(signedIn = false)
        m.openDefault()
        assertEquals(Sheet.SignIn("192.0.2.5:443", "rack"), m.sheet)
    }

    @Test
    fun homeOpensTheDefaultBoxAgainAndLeavesAnOpenOneAlone() {
        boxes()
        m.chooseDefault(m.boxes[0])
        m.openDefault()
        m.poll()
        e.calls.clear()
        m.openDefault()
        assertFalse("it is open: nothing starts again", e.calls.any { it.startsWith("open") })
        m.back()
        m.back()
        assertEquals(Screen.Boxes, m.screen)
        m.settings()
        m.openDefault()
        assertTrue(m.screen is Screen.Viewer)
    }

    @Test
    fun startAfterBootNeedsThePermissionOfAndroid() {
        var asked = 0
        m.askOverlay = { asked++ }
        m.overlay(false)
        m.chooseStartAfterBoot(true)
        assertEquals(1, asked)
        assertFalse("not on before Android allows it", m.startsAfterBoot)
        m.overlay(true)
        assertTrue(m.startsAfterBoot)
        assertEquals("yes", prefs.map[START_AFTER_BOOT])
        m.chooseStartAfterBoot(false)
        assertFalse(m.startsAfterBoot)
        assertEquals("", prefs.map[START_AFTER_BOOT])
        assertEquals(1, asked)
    }

    @Test
    fun kioskModeIsOnWhenAndroidMadeTapKvmTheHomeApp() {
        val wanted = mutableListOf<Boolean>()
        m.setKiosk = { wanted += it }
        m.chooseKiosk(true)
        assertFalse("Android asks first", m.kiosk)
        m.kiosk(true)
        assertTrue(m.kiosk)
        assertEquals("yes", prefs.map[KIOSK])
        m.chooseKiosk(false)
        m.kiosk(false)
        assertFalse(m.kiosk)
        assertEquals(listOf(true, false), wanted)
        assertEquals("", prefs.map[KIOSK])
    }

    @Test
    fun aKioskOpensAStreamThatEndedAgain() {
        boxes()
        var now = LocalDateTime.of(2027, 1, 1, 12, 0)
        m.now = { now }
        m.chooseDefault(m.boxes[0])
        m.openDefault()
        e.calls.clear()
        fun opened() = e.calls.count { it.startsWith("open") }
        e.stream = """{"state":"x","ended":"The box said no"}"""
        m.poll()
        now = now.plusMinutes(5)
        m.poll()
        assertEquals("only a kiosk", 0, opened())
        m.kiosk(true)
        m.poll()
        assertEquals("not at once", 0, opened())
        now = now.plusSeconds(31)
        m.poll()
        assertEquals(1, opened())
        m.poll()
        assertEquals("then it waits again", 1, opened())
    }

    @Test
    fun aKioskInstallsItsUpdateAtNight() {
        boxes()
        val installed = mutableListOf<String>()
        m.installApk = { installed += it }
        var now = LocalDateTime.of(2027, 1, 1, 12, 0)
        m.now = { now }
        m.chooseDefault(m.boxes[0])
        m.openDefault()
        m.kiosk(true)
        e.updateFind = """{"version":"9.9.9"}"""
        m.checkForUpdate(asked = true)
        m.poll()
        assertTrue("not while someone can watch", installed.isEmpty())
        now = now.withHour(3)
        m.poll()
        assertEquals(listOf("/cache/updates/update.apk"), installed)
    }

    @Test
    fun sixDigitsSignIn() {
        m.signInLater("192.0.2.5", "rack")
        m.pairCode("12345")
        assertFalse(e.calls.any { it.startsWith("pairCode") })
        e.pairCode = "This pairing code is wrong, used or expired."
        m.pairCode("654321")
        assertEquals("This pairing code is wrong, used or expired.", (m.sheet as Sheet.SignIn).error)
        e.pairCode = ""
        m.pairCode("123456")
        assertNull(m.sheet)
        assertEquals("Signed in to rack.", m.note)
        assertEquals("pairCode 192.0.2.5", e.calls.last { it.startsWith("pairCode") })
    }
}
