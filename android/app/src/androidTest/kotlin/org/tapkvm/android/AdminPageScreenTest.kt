package org.tapkvm.android

import android.view.View
import android.view.ViewGroup
import android.webkit.WebView
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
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
                        val answer = if (path.startsWith("/open")) {
                            "HTTP/1.1 303 See Other\r\nLocation: /\r\nSet-Cookie: page=1; HttpOnly; Path=/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        } else {
                            val body = "<!doctype html><title>box</title><script>document.title = 'ready ' + (typeof window.tapkvmFiles)</script><p>page"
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
