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
    }

    @Test
    fun withTheSwitchOffTheDailyCheckTellsAndInstallsNothing() {
        m.chooseAutoUpdate(false)
        e.updateFind = """{"version":"1.1.8"}"""
        m.dailyCheck(nowMs = 1_000_000L)
        assertEquals(UpdateState.Found("1.1.8"), m.update)
        assertTrue("the person is told: ${m.note}", m.note.orEmpty().contains("1.1.8"))
        assertTrue(installed.isEmpty())
    }

    @Test
    fun aFailedDailyCheckIsTriedAgainTheSameDayButNotAtOnce() {
        e.updateFind = """{"error":"GitHub does not answer."}"""
        m.dailyCheck(nowMs = 1_000_000L)
        m.dailyCheck(nowMs = 1_000_000L + 60_000L)
        assertEquals("not at once", 1, e.calls.count { it == "updateFind" })
        m.dailyCheck(nowMs = 1_000_000L + 2 * 60 * 60_000L)
        assertEquals("the same day", 2, e.calls.count { it == "updateFind" })
    }

    @Test
    fun aBoxOpenedDuringTheDownloadHoldsTheInstall() {
        val slow = Later()
        val m = AppModel(e, slow, MapPrefs())
        m.updateDir = "/cache/updates"
        m.installApk = { installed += it }
        e.boxes = """[{"name":"rack","address":"192.0.2.5:443","signedIn":true,"tunnel":false,"status":"online"}]"""
        e.updateFind = """{"version":"1.1.8"}"""
        m.poll()
        m.checkForUpdate(asked = false)
        slow.next() // the check ends on the list, and the download starts
        m.open(m.boxes.single())
        slow.next() // the download ends while the viewer shows
        m.poll()
        assertTrue("no install while the viewer shows", installed.isEmpty())
        m.back()
        assertEquals(listOf("/cache/updates/update.apk"), installed)
        m.poll()
        assertEquals("installed once", 1, installed.size)
    }

    @Test
    fun anInstallWaitsWhileASheetIsOpen() {
        val slow = Later()
        val m = AppModel(e, slow, MapPrefs())
        m.installApk = { installed += it }
        e.updateFind = """{"version":"1.1.8"}"""
        m.checkForUpdate(asked = false)
        slow.next()
        m.signInLater("192.0.2.5:443", "rack")
        slow.next()
        assertTrue("a password can be half typed", installed.isEmpty())
        m.closeSheet()
        m.poll()
        assertEquals(1, installed.size)
    }

    @Test
    fun anEngineFailureDoesNotBlockTheNextCheck() {
        lateinit var model: AppModel
        val slow = Later { model.failed(it) }
        model = AppModel(e, slow, MapPrefs())
        e.updateThrows = true
        model.checkForUpdate(asked = true)
        slow.next()
        assertTrue("${model.update}", model.update is UpdateState.Failed)
        e.updateThrows = false
        model.checkForUpdate(asked = true)
        slow.next()
        assertEquals(UpdateState.Current, model.update)
    }

    @Test
    fun withoutPermissionToInstallABackgroundCheckOpensNothing() {
        // Android's settings page opens only after the person selects the button.
        m.mayInstall = { false }
        e.updateFind = """{"version":"1.1.8"}"""
        m.checkForUpdate(asked = false)
        assertTrue(installed.isEmpty())
        assertEquals(UpdateState.Found("1.1.8"), m.update)
        assertTrue(m.note.orEmpty().contains("1.1.8"))
    }

    @Test
    fun theButtonAsksAndroidAndTheUpdateContinuesAfterTheAnswer() {
        var allowed = false
        val questions = mutableListOf<Permit>()
        m.mayInstall = { allowed }
        m.askPermit = { questions += it }
        e.updateFind = """{"version":"1.1.8"}"""
        m.checkForUpdate(asked = true)
        assertEquals(listOf(Permit.Updates), questions)
        repeat(3) { m.poll() }
        assertEquals("one question for each press", 1, questions.size)
        m.permits(mapOf(Permit.Updates to false))
        assertTrue("came back without an answer", installed.isEmpty())
        allowed = true
        m.permits(mapOf(Permit.Updates to true))
        assertEquals("no second press", listOf("/cache/updates/update.apk"), installed)
        assertEquals("one download", 1, e.calls.count { it.startsWith("updateDownload") })
    }

    @Test
    fun anUpdateThatWasOnlyFoundInstallsAfterThePermission() {
        var allowed = false
        m.mayInstall = { allowed }
        e.updateFind = """{"version":"1.1.8"}"""
        m.checkForUpdate(asked = false)
        assertTrue(m.note.orEmpty(), m.note.orEmpty().contains("Permissions"))
        allowed = true
        m.permits(mapOf(Permit.Updates to true))
        assertEquals(1, installed.size)
        // With automatic installs off, the permission starts nothing by itself.
        val other = AppModel(e, AtOnce, MapPrefs()).also { it.installApk = { installed += "other" } }
        other.chooseAutoUpdate(false)
        other.checkForUpdate(asked = false)
        other.permits(mapOf(Permit.Updates to true))
        assertEquals(1, installed.size)
    }

    @Test
    fun anUpdateFoundByItselfAsksForNotificationsToo() {
        // Else a person who never selects the button gets no notice after an update.
        var asked = 0
        m.askNotifications = { asked++ }
        m.checkForUpdate(asked = false)
        assertEquals("nothing found: no question", 0, asked)
        e.boxes = """[{"name":"rack","address":"192.0.2.5:443","signedIn":true,"tunnel":false,"status":"online"}]"""
        m.poll()
        m.open(m.boxes.single())
        e.updateFind = """{"version":"1.1.8"}"""
        m.checkForUpdate(asked = false)
        assertEquals("no question over the picture", 0, asked)
        m.back()
        assertEquals("asked when the update is about to install", 1, asked)
    }

    @Test
    fun theManifestAsksForUpdatesWithoutAQuestion() {
        // Without this permission Android asks before each update, whatever the session says.
        val manifest = java.io.File("src/main/AndroidManifest.xml").readText()
        for (p in listOf("REQUEST_INSTALL_PACKAGES", "UPDATE_PACKAGES_WITHOUT_USER_ACTION")) {
            assertTrue(p, manifest.contains("android.permission.$p"))
        }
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
