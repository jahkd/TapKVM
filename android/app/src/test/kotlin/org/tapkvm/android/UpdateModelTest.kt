package org.tapkvm.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The app's own update (D171): check, download, install; never in the middle of a stream. */
class UpdateModelTest {
    private val e = FakeEngine()
    private val prefs = MapPrefs()
    private val m = AppModel(e, AtOnce, prefs)
    private val installed = mutableListOf<String>()

    init {
        m.updateDir = "/cache/updates"
        m.installApk = { installed += it }
    }

    @Test
    fun theButtonChecksDownloadsAndInstalls() {
        e.updateFind = """{"version":"1.1.8"}"""
        m.checkForUpdate(asked = true)
        assertEquals(listOf("updateFind", "updateDownload /cache/updates"), e.calls.filter { it.startsWith("update") })
        assertEquals(listOf("/cache/updates/update.apk"), installed)
        assertEquals(UpdateState.Installing("1.1.8"), m.update)
    }

    @Test
    fun aCurrentAppSaysSo() {
        m.checkForUpdate(asked = true)
        assertEquals(UpdateState.Current, m.update)
        assertTrue(installed.isEmpty())
    }

    @Test
    fun anErrorIsShownOnlyWhenAsked() {
        e.updateFind = """{"error":"GitHub does not answer."}"""
        m.checkForUpdate(asked = false)
        assertEquals(null, m.note)
        m.checkForUpdate(asked = true)
        assertEquals(UpdateState.Failed("GitHub does not answer."), m.update)
        assertEquals("GitHub does not answer.", m.note)
    }

    @Test
    fun aDownloadThatFailsTheCheckIsNotInstalled() {
        e.updateFind = """{"version":"1.1.8"}"""
        e.updateDownload = """{"error":"tapkvm-android-1.1.8.apk does not match its checksum"}"""
        m.checkForUpdate(asked = true)
        assertTrue(installed.isEmpty())
        assertTrue(m.update is UpdateState.Failed)
    }

    @Test
    fun withAutomaticInstallOffABackgroundCheckOnlyTells() {
        m.chooseAutoUpdate(false)
        e.updateFind = """{"version":"1.1.8"}"""
        m.checkForUpdate(asked = false)
        assertEquals(UpdateState.Found("1.1.8"), m.update)
        assertTrue(e.calls.none { it.startsWith("updateDownload") })
        assertEquals("false", prefs.map["auto-update"])
    }

    @Test
    fun aBackgroundInstallWaitsUntilTheViewerCloses() {
        // Android closes the app while it installs: never in the middle of a stream.
        e.boxes = """[{"name":"rack","address":"192.0.2.5:443","signedIn":true,"tunnel":false,"status":"online"}]"""
        m.poll()
        m.open(m.boxes.single())
        e.updateFind = """{"version":"1.1.8"}"""
        m.checkForUpdate(asked = false)
        assertTrue(installed.isEmpty())
        m.back()
        assertEquals(listOf("/cache/updates/update.apk"), installed)
    }

    @Test
    fun theAutomaticCheckRunsOnceADay() {
        m.dailyCheck(nowMs = 1_000_000L)
        m.dailyCheck(nowMs = 1_000_000L + 60_000L)
        assertEquals(1, e.calls.count { it == "updateFind" })
        m.dailyCheck(nowMs = 1_000_000L + DAY_MS)
        assertEquals(2, e.calls.count { it == "updateFind" })
        m.chooseAutoUpdate(false)
        m.dailyCheck(nowMs = 1_000_000L + 3 * DAY_MS)
        assertEquals("off: no automatic check", 2, e.calls.count { it == "updateFind" })
    }
}

/** The stream in the background, links from other apps, and Recents (Android audit, D177). */
class AppSafetyTest {
    private val e = FakeEngine()
    private val m = AppModel(e, AtOnce, MapPrefs())

    private fun watching() {
        e.boxes = """[{"name":"rack","address":"192.0.2.5:443","signedIn":true,"tunnel":false,"status":"online"}]"""
        m.poll()
        m.open(m.boxes.single())
        e.stream = e.stream.replace("\"control\":false", "\"control\":true")
        m.poll()
    }

    @Test
    fun theStreamStopsInTheBackgroundAndComesBack() {
        watching()
        m.stopped()
        assertEquals(listOf("control false", "close"), e.calls.filter { it == "control false" || it == "close" })
        e.calls.clear()
        m.started()
        assertEquals(listOf("open 192.0.2.5:443"), e.calls.filter { it.startsWith("open") })
        assertTrue(m.screen is Screen.Viewer)
    }

    @Test
    fun theBoxListInTheBackgroundStopsNothingElse() {
        m.stopped()
        m.started()
        assertTrue(e.calls.none { it == "close" || it.startsWith("open") })
    }

    @Test
    fun aLinkFromAnotherAppAsksToCheckTheCode() {
        m.code("tapkvm://pair?host=192.0.2.5&code=123456&fp=" + "cd".repeat(32), fromOtherApp = true)
        assertTrue((m.sheet as Sheet.Pair).fromOtherApp)
        m.closeSheet()
        m.code("tapkvm://pair?host=192.0.2.5&code=123456&fp=" + "cd".repeat(32))
        assertFalse((m.sheet as Sheet.Pair).fromOtherApp)
    }

    @Test
    fun theRemoteScreenAndTheSignInAreNotInRecents() {
        assertTrue(recentsPictureAllowed(Screen.Boxes, null))
        assertFalse(recentsPictureAllowed(Screen.Viewer("192.0.2.5", "rack"), null))
        assertFalse(recentsPictureAllowed(Screen.Boxes, Sheet.SignIn("192.0.2.5", "rack")))
        assertTrue(recentsPictureAllowed(Screen.Settings, null))
    }
}
