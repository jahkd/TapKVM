package org.tapkvm.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

private const val BOX = "192.0.2.5:443"
private const val LINK = """{"link":"http://127.0.0.1:4711/open?k=abc"}"""

/** The box's admin page in the app, and its switch (D185). */
class AdminPageTest {
    private val e = FakeEngine().apply {
        boxes = """[{"name":"rack","address":"$BOX","signedIn":true,"tunnel":true,"status":"online"},{"name":"lab","address":"192.0.2.6:443","signedIn":false,"tunnel":false,"status":"online"}]"""
    }
    private val m = AppModel(e, AtOnce, MapPrefs()).apply { poll() }
    private val rack get() = m.boxes[0]
    private fun asked() = e.calls.filter { it.startsWith("adminPage") }

    @Test
    fun atHomeThePageOpensAtOnceAndBackClosesIt() {
        e.pageReplies += LINK
        m.openPage(rack)
        assertEquals(Screen.AdminPage(BOX, "rack", "http://127.0.0.1:4711/open?k=abc", Screen.Boxes), m.screen)
        assertTrue(m.back())
        assertEquals(Screen.Boxes, m.screen)
        assertEquals(listOf("adminPageOpen $BOX", "adminPageClose"), asked())
        assertTrue(e.watching)
    }

    @Test
    fun awayTheBoxAsksForTheCodeUntilItIsRight() {
        e.pageReplies += listOf("""{"confirm":"code"}""", """{"confirm":"code","why":"That code is wrong."}""", LINK)
        m.openPage(rack)
        assertEquals(Sheet.PageConfirm(BOX, "rack", PageAsk.Open, code = true), m.sheet)
        m.confirmPage("111111")
        assertEquals("That code is wrong.", (m.sheet as Sheet.PageConfirm).error)
        m.confirmPage(" ")
        m.confirmPage("123456")
        assertNull(m.sheet)
        assertTrue(m.screen is Screen.AdminPage)
        assertEquals(listOf("adminPageOpen $BOX", "adminPageOpen $BOX code 111111", "adminPageOpen $BOX code 123456"), asked())
    }

    /** An old web view shows the page without colours and with the menu over it: say what to do instead. */
    @Test
    fun anOldWebViewGetsAMessageNotABrokenPage() {
        for ((version, opens) in listOf("101.0.4951.61" to false, "110.0.1" to false, null to false, "111.0.5563.58" to true, "143.0.7000.1" to true)) {
            val m = AppModel(e, AtOnce, MapPrefs()) { majorOf(version) }.apply { poll() }
            e.pageReplies.clear()
            e.pageReplies += LINK
            m.openPage(m.boxes[0])
            assertEquals("$version", opens, m.screen is Screen.AdminPage)
            assertEquals("$version", if (opens) null else OLD_WEB_VIEW, m.note)
        }
    }

    @Test
    fun aClosedSheetOpensNoPage() {
        val later = Later()
        val m = AppModel(e, later, MapPrefs()).apply { poll() }
        e.pageReplies += listOf("""{"confirm":"password"}""", LINK)
        m.openPage(m.boxes[0])
        later.next()
        m.confirmPage("secret")
        m.closeSheet()
        later.next()
        assertEquals(Screen.Boxes, m.screen)
        assertEquals("adminPageClose", asked().last())
        assertNull(m.pageBusy)
    }

    @Test
    fun aPageThatComesWhileABoxIsOpenIsClosed() {
        val later = Later()
        val m = AppModel(e, later, MapPrefs()).apply { poll() }
        e.pageReplies += LINK
        m.openPage(m.boxes[0])
        m.open(m.boxes[0])
        later.next()
        assertTrue(m.screen is Screen.Viewer)
        assertEquals("adminPageClose", asked().last())
    }

    /** The router gave the box another address while the settings are open (D192). */
    @Test
    fun aBoxWithANewAddressKeepsItsSwitch() {
        m.settings()
        e.boxes = e.boxes.replace(BOX, "192.0.2.77:443")
        m.poll()
        m.poll()
        assertEquals(listOf("adminPage $BOX", "adminPage 192.0.2.77:443"), asked())
        assertTrue(m.pages["192.0.2.77:443"]!!.isSuccess)
    }

    @Test
    fun theSettingsAskOnlyTheSignedInBoxes() {
        m.settings()
        assertEquals(listOf("adminPage $BOX"), asked())
        assertEquals(PageStatus(remote = false, tunnel = true, canOpen = true, canChange = true), m.pages[BOX]?.getOrThrow())
    }

    @Test
    fun theSwitchChangesAfterThePasswordAndIsReadAgain() {
        m.settings()
        e.pageReplies += listOf("""{"confirm":"password"}""", """{"remote":true}""")
        m.setPageRemote(rack, true)
        assertEquals(Sheet.PageConfirm(BOX, "rack", PageAsk.TurnOn, code = false), m.sheet)
        e.page = """{"remote":true,"tunnel":true,"canOpen":true,"canChange":true}"""
        m.confirmPage("secret")
        assertNull(m.sheet)
        assertEquals("The admin page over the internet is on.", m.note)
        assertTrue(m.pages[BOX]!!.getOrThrow().remote)
        assertTrue("adminPageRemote $BOX true password secret" in e.calls)
    }

    @Test
    fun aRefusalIsSaid() {
        e.pageReplies += """{"error":"The admin page over the internet is off."}"""
        m.openPage(rack)
        assertEquals("The admin page over the internet is off.", m.note)
        assertEquals(Screen.Boxes, m.screen)
        assertNull(m.pageBusy)
    }

    @Test
    fun thePageAndItsCheckStayOutOfRecentsAndOfTexts() {
        val page = Screen.AdminPage(BOX, "rack", "http://127.0.0.1:1/open?k=abc", Screen.Boxes)
        assertFalse(recentsPictureAllowed(page, null))
        assertFalse(recentsPictureAllowed(Screen.Settings, Sheet.PageConfirm(BOX, "rack", PageAsk.Open, true)))
        assertFalse("abc" in page.toString())
        assertFalse("abc" in PageReply.Link("k=abc").toString())
    }

    @Test
    fun anUpdateWaitsForThePageToClose() {
        val installed = mutableListOf<String>()
        m.installApk = { installed += it }
        e.pageReplies += LINK
        m.openPage(rack)
        e.updateFind = """{"version":"9.9.9"}"""
        m.checkForUpdate(asked = true)
        m.poll()
        assertTrue(installed.isEmpty())
        m.back()
        m.poll()
        assertEquals(1, installed.size)
    }

    @Test
    fun onlyThePagesOwnAddressOpensInTheApp() {
        val link = "http://127.0.0.1:4711/open?k=abc"
        for (u in listOf("http://127.0.0.1:4711/", "http://127.0.0.1:4711/api/audit/download?x=1")) assertTrue(u, isOfPage(u, link))
        for (u in listOf(
            "http://127.0.0.1:4712/", "https://127.0.0.1:4711/", "http://localhost:4711/", "http://192.0.2.1:4711/",
            "http://127.0.0.1:4711@example.com/", "http://a@127.0.0.1:4711/", "file:///data/x", "intent://x", "javascript:alert(1)", "", "::",
        )) assertFalse(u, isOfPage(u, link))
    }

    @Test
    fun theTextSaysWhyThereIsNoSwitch() {
        val s = PageStatus(remote = false, tunnel = true, canOpen = true, canChange = true)
        assertNull(pageText(Result.success(s)))
        assertEquals("Asking the box…", pageText(null))
        assertTrue("no remote access" in pageText(Result.success(s.copy(tunnel = false)))!!)
        assertTrue("cannot open" in pageText(Result.success(s.copy(canOpen = false)))!!)
        assertEquals("No answer.", pageText(Result.failure(Failure("No answer."))))
    }
}
