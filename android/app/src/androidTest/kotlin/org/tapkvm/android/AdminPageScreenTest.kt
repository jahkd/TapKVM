package org.tapkvm.android

import android.app.Activity
import android.content.ContentValues
import android.content.Intent
import android.net.Uri
import android.provider.MediaStore
import android.view.View
import android.view.ViewGroup
import android.webkit.WebView
import androidx.activity.compose.LocalActivityResultRegistryOwner
import androidx.activity.result.ActivityResultRegistry
import androidx.activity.result.ActivityResultRegistryOwner
import androidx.activity.result.contract.ActivityResultContract
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.core.app.ActivityOptionsCompat
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.FileNotFoundException
import java.net.InetAddress
import java.net.ServerSocket
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

/** The real web view with a small page on this phone's own port, as the engine serves it (D185). */
@RunWith(AndroidJUnit4::class)
class AdminPageScreenTest {
    @get:Rule
    val rule = createComposeRule()

    private val asked = CopyOnWriteArrayList<String>()
    private val port = ServerSocket(0, 8, InetAddress.getByName("127.0.0.1"))
    private val at = "http://127.0.0.1:${port.localPort}"

    init {
        thread(isDaemon = true) {
            while (true) {
                val c = runCatching { port.accept() }.getOrNull() ?: break
                thread(isDaemon = true) {
                    c.use {
                        val r = it.getInputStream().bufferedReader()
                        val first = r.readLine() ?: return@use
                        var cookie = ""
                        while (true) {
                            val l = r.readLine() ?: break
                            if (l.isEmpty()) break
                            if (l.startsWith("Cookie:", ignoreCase = true)) cookie = l.substringAfter(':').trim()
                        }
                        val path = first.split(' ')[1]
                        asked += "$path $cookie".trim()
                        val answer = if (path == "/file") {
                            "HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Disposition: attachment; filename=\"export.zip\"\r\nContent-Length: 5\r\nConnection: close\r\n\r\nbytes"
                        } else if (path.startsWith("/open")) {
                            "HTTP/1.1 303 See Other\r\nLocation: /\r\nSet-Cookie: page=1; HttpOnly; Path=/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        } else {
                            val body = "<!doctype html><title>box</title><script>document.title = 'ready ' + (typeof window.tapkvmFiles)</script>" +
                                "<input type=file style='position:fixed;inset:0;width:100vw;height:100vh' onchange=\"this.files[0].text().then(t => fetch('/up?' + this.files[0].size + t))\">"
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: ${body.length}\r\nConnection: close\r\n\r\n$body"
                        }
                        it.getOutputStream().write(answer.toByteArray())
                    }
                }
            }
        }
    }

    @After
    fun end() = port.close()

    private fun web(v: View): WebView? = v as? WebView ?: (v as? ViewGroup)?.let { g -> (0 until g.childCount).firstNotNullOfOrNull { web(g.getChildAt(it)) } }

    /** What the picker of Android would give: each question gets [picked]. */
    private class Picker(var picked: Uri) : ActivityResultRegistry() {
        val questions = CopyOnWriteArrayList<Any?>()
        override fun <I, O> onLaunch(requestCode: Int, contract: ActivityResultContract<I, O>, input: I, options: ActivityOptionsCompat?) {
            questions += input
            dispatchResult(requestCode, Activity.RESULT_OK, Intent().setData(picked))
        }
    }

    private val resolver = InstrumentationRegistry.getInstrumentation().targetContext.contentResolver
    private fun document(name: String) = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, ContentValues().apply { put(MediaStore.MediaColumns.DISPLAY_NAME, name) })!!
    // A new document has no file until the first bytes are written.
    private fun text(u: Uri) = try {
        resolver.openInputStream(u)!!.bufferedReader().use { it.readText() }
    } catch (_: FileNotFoundException) {
        ""
    }

    @Test
    fun filesGoBothWaysAndThePageHasTheThemeOfTheApp() {
        val e = FakeEngine().apply { boxes = """[{"name":"rack","address":"192.0.2.5:443","signedIn":true,"tunnel":true,"status":"online"}]""" }
        val m = AppModel(e, AtOnce, MapPrefs())
        m.poll()
        val saved = document("tapkvm-test-saved")
        val made = document("tapkvm-test-made")
        val mine = document("tapkvm-test-mine").also { u -> resolver.openOutputStream(u)!!.use { it.write("abc".toByteArray()) } }
        try {
            val picker = Picker(saved)
            val owner = object : ActivityResultRegistryOwner {
                override val activityResultRegistry = picker
            }
            lateinit var root: View
            rule.setContent {
                root = LocalView.current.rootView
                CompositionLocalProvider(LocalActivityResultRegistryOwner provides owner) {
                    TapKvmTheme(m.theme) { (m.screen as? Screen.AdminPage)?.let { AdminPageScreen(m, it) {} } }
                }
            }
            fun js(code: String): String {
                val done = CountDownLatch(1)
                var r = ""
                rule.runOnIdle { web(root)!!.evaluateJavascript(code) { r = it; done.countDown() } }
                assertTrue(done.await(10, TimeUnit.SECONDS))
                return r
            }
            for (theme in listOf(Theme.Dark, Theme.Light)) {
                e.pageReplies += """{"link":"$at/open?k=abc"}"""
                rule.runOnIdle { m.chooseTheme(theme); m.openPage(m.boxes[0]) }
                rule.waitUntil(20_000) { rule.runOnIdle { web(root)?.title == "ready object" } }
                assertEquals("$theme", "${theme == Theme.Dark}", js("matchMedia('(prefers-color-scheme: dark)').matches"))
                if (theme == Theme.Dark) rule.runOnIdle { m.back() }
            }

            // A file of the box, with the cookie of the page.
            js("location.href = '/file'; 1")
            rule.waitUntil(10_000) { text(saved) == "bytes" }
            assertEquals("export.zip", picker.questions.last())
            assertTrue("$asked", asked.count { it == "/file page=1" } >= 2)
            // A file that the page makes.
            picker.picked = made
            js("tapkvmFiles.save('../codes.txt', btoa('hello')); 1")
            rule.waitUntil(10_000) { text(made) == "hello" }
            assertEquals("codes.txt", picker.questions.last())
            // A file of the phone.
            picker.picked = mine
            rule.onNodeWithTag("admin-page").performTouchInput { click() }
            rule.waitUntil(10_000) { asked.any { it.startsWith("/up?3abc") } }
        } finally {
            listOf(saved, made, mine).forEach { resolver.delete(it, null, null) }
        }
    }

    @Test
    fun thePageLoadsWithItsCookieAndNothingElseOpens() {
        val e = FakeEngine().apply {
            boxes = """[{"name":"rack","address":"192.0.2.5:443","signedIn":true,"tunnel":true,"status":"online"}]"""
            pageReplies += """{"link":"$at/open?k=abc"}"""
        }
        val m = AppModel(e, AtOnce, MapPrefs())
        m.poll()
        lateinit var root: View
        rule.setContent {
            root = LocalView.current.rootView
            TapKvmTheme(m.theme) {
                when (val s = m.screen) {
                    is Screen.AdminPage -> AdminPageScreen(m, s) {}
                    else -> BoxesScreen(m) {}
                }
            }
        }
        rule.runOnIdle { m.openPage(m.boxes[0]) }
        rule.onNodeWithTag("admin-page").assertIsDisplayed()
        rule.waitUntil(20_000) { rule.runOnIdle { web(root)?.title == "ready object" } }
        assertEquals("/open?k=abc", asked[0])
        assertEquals("/ page=1", asked[1])

        // A link to anywhere else, and to another port of this phone, stays where it is.
        val done = CountDownLatch(1)
        rule.runOnIdle {
            web(root)!!.evaluateJavascript("location.href = 'http://127.0.0.1:1/other'; 1") { done.countDown() }
        }
        assertTrue(done.await(10, TimeUnit.SECONDS))
        Thread.sleep(700)
        rule.runOnIdle { assertEquals("$at/", web(root)!!.url) }

        rule.onNodeWithContentDescription("Close the admin page").performClick()
        rule.runOnIdle {
            assertEquals(Screen.Boxes, m.screen)
            assertTrue("adminPageClose" in e.calls)
        }
    }
}
