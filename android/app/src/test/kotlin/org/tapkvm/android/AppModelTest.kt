package org.tapkvm.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AppModelTest {
    @Test
    fun aChoiceSavedByANewerVersionIsTheDefaultHere() {
        val newer = MapPrefs().apply { map["theme"] = "Contrast"; map["fit"] = "Smart" }
        val a = AppModel(FakeEngine(), AtOnce, newer)
        assertEquals(Theme.Auto, a.theme)
        assertEquals(Fit.Stretch, a.fit)
    }

    private val e = FakeEngine()
    private val prefs = MapPrefs()
    private val m = AppModel(e, AtOnce, prefs)

    private fun signedIn(): SavedBox {
        e.boxes = """[{"name":"rack","address":"192.0.2.5:443","signedIn":true,"tunnel":false,"status":"online"}]"""
        m.poll()
        return m.boxes.single()
    }

    @Test
    fun addingABoxChecksItsCertificateThenAsksToSignIn() {
        m.open(Sheet.Add)
        m.add(" 192.0.2.5 ")
        val t = m.sheet as Sheet.Trust
        assertEquals("rack", t.contact!!.getOrThrow().name)
        m.accept()
        assertTrue(e.calls.contains("trust 192.0.2.5 rack"))
        assertEquals(Sheet.SignIn("192.0.2.5", "rack"), m.sheet)
        m.signIn("admin", "pw", "")
        assertNull("signed in: the sheet closes", m.sheet)
        assertTrue(e.calls.contains("signIn 192.0.2.5 admin"))
    }

    @Test
    fun aCertificateThatDiffersCannotBeAccepted() {
        e.contact = """{"name":"rack","protocol":5,"fingerprint":"${"ab".repeat(32)}","reported":"${"ef".repeat(32)}"}"""
        m.add("192.0.2.5")
        m.accept()
        assertTrue(m.sheet is Sheet.Trust)
        assertFalse(e.calls.any { it.startsWith("trust") })
    }

    @Test
    fun aFailedSignInKeepsTheSheetWithTheReason() {
        m.signInLater("192.0.2.5", "rack")
        e.signIn = "Wrong username or password."
        m.signIn("admin", "bad", "")
        assertEquals("Wrong username or password.", (m.sheet as Sheet.SignIn).error)
        m.signIn("", "pw", "")
        assertEquals("no call without a username", 1, e.calls.count { it.startsWith("signIn") })
    }

    @Test
    fun aSignedInBoxCanBeSignedInToAgain() {
        // The box can refuse the saved sign-in: an administrator removed this phone, or it expired.
        val b = signedIn()
        assertEquals("Sign in again", signInLabel(b))
        assertEquals("Sign in", signInLabel(b.copy(signedIn = false)))
        m.signInLater(b.address, b.name)
        m.signIn("admin", "pw", "")
        assertTrue(e.calls.contains("signIn 192.0.2.5:443 admin"))
    }

    @Test
    fun theSameBoxIsNotAddedTwice() {
        signedIn()
        m.add("192.0.2.5:443")
        assertNull(m.sheet)
        assertEquals("This box is already on the list.", m.note)
    }

    @Test
    fun aBoxNotSignedInOpensTheSignInSheet() {
        e.boxes = """[{"name":"rack","address":"192.0.2.5:443","signedIn":false,"tunnel":false,"status":"online"}]"""
        m.poll()
        m.open(m.boxes.single())
        assertTrue(m.sheet is Sheet.SignIn)
        assertEquals(Screen.Boxes, m.screen)
    }

    @Test
    fun backFromTheViewerStopsTheStreamAndLooksForBoxesAgain() {
        m.open(signedIn())
        assertEquals(Screen.Viewer("192.0.2.5:443", "rack"), m.screen)
        assertFalse(e.watching)
        assertTrue(m.back())
        assertEquals(Screen.Boxes, m.screen)
        assertTrue(e.calls.contains("close"))
        assertTrue("the list checks the boxes again", e.watching)
        assertFalse("Back on the list leaves the app", m.back())
    }

    @Test
    fun backClosesASheetFirstThenFullScreen() {
        m.open(signedIn())
        m.toggleFullScreen()
        m.open(Sheet.More)
        assertTrue(m.back())
        assertNull(m.sheet)
        assertTrue(m.fullScreen)
        assertTrue(m.back())
        assertFalse(m.fullScreen)
        assertTrue(m.screen is Screen.Viewer)
    }

    @Test
    fun keysNeedControlAndTheStickyModifiersGoWithTheNextKey() {
        m.open(signedIn())
        m.poll()
        m.key("Enter")
        assertEquals("Take control first.", m.note)
        e.stream = e.stream.replace("\"control\":false", "\"control\":true")
        m.poll()
        m.toggleSticky("ControlLeft")
        m.key("KeyC")
        assertTrue(e.calls.contains("key KeyC [ControlLeft]"))
        assertTrue("the modifier lets go after one key", m.sticky.isEmpty())
    }

    @Test
    fun aTypedTextGoesOnlyWithSend() {
        m.open(signedIn())
        e.stream = e.stream.replace("\"control\":false", "\"control\":true")
        m.poll()
        assertTrue(m.sendTyped("hello"))
        m.toggleSticky("ControlLeft")
        assertTrue(m.sendTyped("c"))
        assertTrue(m.sticky.isEmpty())
        assertTrue("Send in an empty field is Enter", m.sendTyped(""))
        assertEquals(listOf("typed hello []", "typed c [ControlLeft]", "key Enter []"), e.calls.filter { it.startsWith("typed") || it.startsWith("key") })
    }

    @Test
    fun aPairingCodeOpensThePairSheetAndAnythingElseSaysWhy() {
        m.code("https://example.com")
        assertEquals("Not a pairing code.", m.note)
        m.code("tapkvm://pair?x")
        m.pair()
        assertTrue(e.calls.contains("pair Phone 8 (1a2b)"))
        assertEquals("Paired with rack.", m.note)
    }

    /** The box is slow and the person closes the sheet: the engine does not keep the box. */
    @Test
    fun aPairingWhoseSheetIsClosedIsNotKept() {
        val slow = Later()
        val m = AppModel(e, slow, prefs)
        m.code("tapkvm://pair?x")
        m.pair()
        m.code("tapkvm://pair?x", fromOtherApp = true)
        assertTrue("the same code again changes nothing", (m.sheet as Sheet.Pair).busy)
        assertTrue(m.back())
        slow.next()
        assertEquals("The pairing with rack was stopped. This phone can be on the list of devices of the box.", m.note)
        // Another code while the first one runs: only the second one counts.
        m.code("tapkvm://pair?x")
        m.pair()
        m.code("tapkvm://pair?y")
        m.pair()
        slow.next()
        assertTrue("the second one still runs", (m.sheet as Sheet.Pair).busy)
        slow.next()
        assertNull(m.sheet)
        assertEquals("Paired with rack.", m.note)
    }

    /** Two pairings with one code: the late failure of the first one is not that of the second. */
    @Test
    fun aLateFailureOfAnEarlierPairingChangesNothing() {
        val slow = Later()
        val m = AppModel(e, slow, prefs)
        m.code("tapkvm://pair?x")
        m.pair()
        assertTrue(m.back())
        m.code("tapkvm://pair?x")
        m.pair()
        e.pairFails = "timed out"
        slow.next()
        assertTrue("the second one still runs", (m.sheet as Sheet.Pair).busy)
        assertNull((m.sheet as Sheet.Pair).error)
        e.pairFails = null
        // Closed while it runs: the box is not kept.
        assertTrue(m.back())
        slow.next()
        assertEquals("The pairing with rack was stopped. This phone can be on the list of devices of the box.", m.note)
    }

    /** As on the desktop and in the admin page (D133). */
    @Test
    fun thePictureIsStretchedUntilAnotherSizeIsChosen() {
        assertEquals(Fit.Stretch, m.fit)
    }

    @Test
    fun theThemeAndThePictureSizeAreKept() {
        m.chooseTheme(Theme.Dark)
        m.chooseFit(Fit.Crop)
        val again = AppModel(e, AtOnce, prefs)
        assertEquals(Theme.Dark, again.theme)
        assertEquals(Fit.Crop, again.fit)
    }

    @Test
    fun aBoxIsRemovedFromItsMenu() {
        val b = signedIn()
        m.askRemove(b)
        m.remove()
        assertTrue(e.calls.contains("remove 192.0.2.5:443"))
        assertEquals("Removed rack.", m.note)
    }

    @Test
    fun anEditWithNoNameSaysSo() {
        m.edit(signedIn())
        m.saveEdit(" ", "")
        assertEquals("Give the box a name.", (m.sheet as Sheet.Edit).error)
        m.saveEdit("Rack 2", "kvm.example.com")
        assertTrue(e.calls.contains("edit 192.0.2.5:443 Rack 2 kvm.example.com"))
    }

    @Test
    fun aFailedTaskEndsTheWaitWithTheReason() {
        m.signInLater("10.0.0.5", "rack")
        e.signIn = ""
        val busy = (m.sheet as Sheet.SignIn).copy(busy = true)
        m.open(busy)
        m.failed("The engine stopped.")
        assertEquals(Sheet.SignIn("10.0.0.5", "rack", busy = false, error = "The engine stopped."), m.sheet)

        m.add("10.0.0.6")
        m.open(Sheet.Trust("10.0.0.6", null))
        m.failed("The engine stopped.")
        assertEquals("The engine stopped.", (m.sheet as Sheet.Trust).contact!!.exceptionOrNull()!!.message)

        m.closeSheet()
        m.failed("The engine stopped.")
        assertEquals("The engine stopped.", m.note)
    }

    @Test
    fun backGoesFromAboutAndDiagnosticsToTheSettings() {
        val m = AppModel(FakeEngine(), AtOnce, MapPrefs())
        for (page in listOf(Screen.About, Screen.Diagnostics)) {
            m.settings()
            m.show(page)
            assertEquals(page, m.screen)
            assertTrue(m.back())
            assertEquals(Screen.Settings, m.screen)
            assertTrue(m.back())
            assertEquals(Screen.Boxes, m.screen)
        }
    }

    @Test
    fun theProjectLinksComeFromTheRepository() {
        assertEquals(
            listOf("Project page" to "https://github.com/owner/name", "Open-source notices" to "https://github.com/owner/name/blob/HEAD/THIRD_PARTY_NOTICES.md"),
            projectLinks("owner/name"),
        )
        assertEquals("a build without a repository", emptyList<Pair<String, String>>(), projectLinks(""))
    }
}
