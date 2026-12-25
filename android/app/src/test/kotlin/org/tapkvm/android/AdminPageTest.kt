package org.tapkvm.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

private const val BOX = "192.0.2.5:443"
private const val LAB = "192.0.2.6:443"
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

    /** The router gave the box another address while its options are open (D192). */
    @Test
    fun aBoxWithANewAddressKeepsItsSwitch() {
        m.pageOptions(rack)
        e.boxes = e.boxes.replace(BOX, "192.0.2.77:443")
        m.poll()
        m.poll()
        assertEquals(listOf("adminPage $BOX", "adminPage 192.0.2.77:443"), asked())
        assertEquals(Sheet.Page("192.0.2.77:443", "rack"), m.sheet)
        assertTrue(m.pages["192.0.2.77:443"]!!.isSuccess)
    }

    @Test
    fun theOptionsOfARemovedBoxClose() {
        m.pageOptions(rack)
        e.boxes = "[]"
        m.poll()
        assertNull(m.sheet)
    }

    /** Only the box whose options open is asked, one time: not at each poll, and not from the settings. */
    @Test
    fun theBoxIsAskedWhenItsOptionsOpen() {
        m.settings()
        m.poll()
        m.back()
        assertEquals(emptyList<String>(), asked())
        m.pageOptions(rack)
        repeat(3) { m.poll() }
        assertEquals(listOf("adminPage $BOX"), asked())
        assertEquals(PageStatus(remote = false, tunnel = true, canOpen = true, canChange = true), m.pages[BOX]?.getOrThrow())
        // Opened again: the box is asked again, and the old answer does not show meanwhile.
        m.closeSheet()
        val later = Later()
        val slow = AppModel(e, later, MapPrefs()).apply { poll() }
        slow.pageOptions(slow.boxes[0])
        later.next()
        slow.closeSheet()
        slow.pageOptions(slow.boxes[0])
        assertNull(slow.pages[BOX])
        later.next()
        assertTrue(slow.pages[BOX]!!.isSuccess)
    }

    @Test
    fun theSwitchChangesAfterThePasswordAndIsReadAgain() {
        m.pageOptions(rack)
        e.pageReplies += listOf("""{"confirm":"password"}""", """{"remote":true}""")
        m.setPageRemote(rack, true)
        val options = Sheet.Page(BOX, "rack")
        assertEquals(Sheet.PageConfirm(BOX, "rack", PageAsk.TurnOn, code = false, from = options), m.sheet)
        e.page = """{"remote":true,"tunnel":true,"canOpen":true,"canChange":true}"""
        m.confirmPage("secret")
        // Back at the options of the box, with the switch as the box has it now.
        assertEquals(options, m.sheet)
        assertEquals("The admin page over the internet is on.", m.note)
        assertTrue(m.pages[BOX]!!.getOrThrow().remote)
        assertTrue("adminPageRemote $BOX true password secret" in e.calls)
    }

    @Test
    fun cancelAndBackGoFromTheCheckToTheOptions() {
        m.pageOptions(rack)
        for (leave in listOf<() -> Unit>({ m.closeSheet() }, { assertTrue(m.back()) })) {
            e.pageReplies += """{"confirm":"code"}"""
            m.setPageRemote(rack, true)
            assertTrue(m.sheet is Sheet.PageConfirm)
            leave()
            assertEquals(Sheet.Page(BOX, "rack"), m.sheet)
        }
        assertEquals("one question about the status", 1, asked().count { it == "adminPage $BOX" })
        assertTrue(m.back())
        assertNull(m.sheet)
    }

    @Test
    fun thePageOpensFromTheOptionsAndBackGoesToTheList() {
        m.pageOptions(rack)
        e.pageReplies += listOf("""{"confirm":"code"}""", LINK)
        m.openPage(rack)
        m.confirmPage("123456")
        assertNull(m.sheet)
        assertTrue(m.screen is Screen.AdminPage)
        m.back()
        assertEquals(Screen.Boxes, m.screen)
    }

    @Test
    fun optionsClosedWhileTheBoxIsAskedOpenNoPage() {
        val later = Later()
        val m = AppModel(e, later, MapPrefs()).apply { poll() }
        e.pageReplies += LINK
        m.pageOptions(m.boxes[0])
        later.next()
        m.openPage(m.boxes[0])
        m.closeSheet()
        later.next()
        assertEquals(Screen.Boxes, m.screen)
        assertEquals("adminPageClose", asked().last())
    }

    private val two = """[{"name":"rack","address":"$BOX","signedIn":true,"tunnel":true,"status":"online"},{"name":"lab","address":"$LAB","signedIn":true,"tunnel":true,"status":"online"}]"""

    /** One box is slow, and the person looks at another one: its options never show the first one's error. */
    @Test
    fun aLateErrorStaysWithItsBox() {
        e.boxes = two
        val later = Later()
        val m = AppModel(e, later, MapPrefs()).apply { poll() }
        m.pageOptions(m.boxes[0])
        later.next()
        e.pageReplies += """{"error":"The box did not answer."}"""
        m.openPage(m.boxes[0])
        m.closeSheet()
        m.pageOptions(m.boxes[1])
        later.next()
        assertEquals(Sheet.Page(LAB, "lab"), m.sheet)
        assertEquals("rack: The box did not answer.", m.note)
    }

    /** The box said that the switch changed: it shows that at once, also when the box then stops answering. */
    @Test
    fun theSwitchShowsTheChangeAtOnce() {
        val later = Later()
        val m = AppModel(e, later, MapPrefs()).apply { poll() }
        m.pageOptions(m.boxes[0])
        later.next()
        e.pageReplies += """{"remote":true}"""
        m.setPageRemote(m.boxes[0], true)
        later.next()
        assertNull(m.pageBusy)
        assertTrue(m.pages[BOX]!!.getOrThrow().remote)
    }

    /** The box moves (D192) while it is asked: the answer still counts, then the options follow the box. */
    @Test
    fun aNewAddressDuringAQuestionLosesNoAnswer() {
        val later = Later()
        val m = AppModel(e, later, MapPrefs()).apply { poll() }
        m.pageOptions(m.boxes[0])
        later.next()
        e.pageReplies += """{"confirm":"code"}"""
        m.setPageRemote(m.boxes[0], true)
        e.boxes = e.boxes.replace(BOX, "192.0.2.77:443")
        m.poll()
        later.next()
        assertTrue("${m.sheet}", m.sheet is Sheet.PageConfirm)
        m.closeSheet()
        m.poll()
        assertEquals(Sheet.Page("192.0.2.77:443", "rack"), m.sheet)
    }

    /** The options closed and opened again: the answer to the first question does not replace the second. */
    @Test
    fun anOldStatusDoesNotReplaceANewOne() {
        val waiting = mutableListOf<() -> Unit>()
        val m = AppModel(e, object : Runner {
            override fun <T> run(work: () -> T, done: (T) -> Unit) {
                waiting += { done(work()) }
            }
        }, MapPrefs()).apply { poll() }
        m.pageOptions(m.boxes[0])
        m.closeSheet()
        m.pageOptions(m.boxes[0])
        waiting[1]()
        e.page = """{"error":"The box did not answer."}"""
        waiting[0]()
        assertTrue(m.pages[BOX]!!.isSuccess)
    }

    /** A note is under the open sheet, where nobody sees it: the options say it themselves. */
    @Test
    fun aRefusalShowsInTheOptions() {
        val old = AppModel(e, AtOnce, MapPrefs()) { 1 }.apply { poll() }
        old.pageOptions(old.boxes[0])
        old.openPage(old.boxes[0])
        assertEquals(OLD_WEB_VIEW, (old.sheet as Sheet.Page).error)
        m.pageOptions(rack)
        e.pageReplies += listOf("""{"error":"The box is busy."}""", """{"confirm":"code"}""")
        m.openPage(rack)
        assertEquals("The box is busy.", (m.sheet as Sheet.Page).error)
        assertNull(m.note)
        // The next try starts without the old error.
        m.openPage(rack)
        m.closeSheet()
        assertEquals(Sheet.Page(BOX, "rack"), m.sheet)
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
