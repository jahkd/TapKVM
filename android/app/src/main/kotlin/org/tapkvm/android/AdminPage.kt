package org.tapkvm.android

import android.annotation.SuppressLint
import android.net.Uri
import android.util.Base64
import android.view.ContextThemeWrapper
import android.view.ViewGroup
import android.webkit.CookieManager
import android.webkit.JavascriptInterface
import android.webkit.RenderProcessGoneDetail
import android.webkit.URLUtil
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebStorage
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import java.io.OutputStream
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL
import kotlin.concurrent.thread

/** The oldest Android System WebView that draws the page: its colours and layers came with Chrome 111. */
const val WEB_VIEW_MIN = 111
const val OLD_WEB_VIEW = "Android System WebView is too old for the admin page. Update it in Google Play, then try again."

/** The first number of a version such as "124.0.6367.219"; 0 for none. */
fun majorOf(version: String?): Int = version?.substringBefore('.')?.trim()?.toIntOrNull() ?: 0

/** Whether [url] is of the page that [link] opened: the same port of this phone, nothing else. */
fun isOfPage(url: String, link: String): Boolean {
    fun origin(s: String) = runCatching { URI(s) }.getOrNull()?.takeIf { it.rawUserInfo == null }?.let { Triple(it.scheme, it.host, it.port) }
    return origin(link)?.let { it == origin(url) } ?: false
}

/** What a file to save is called, and how its bytes are written. */
private class ToSave(val write: (OutputStream) -> Unit)

/** Files that the page makes itself (recovery codes, a key, a picture): its script gives them here. */
private class PageFiles(private val save: (String, ByteArray) -> Unit) {
    @JavascriptInterface
    fun save(name: String, base64: String) = save(name.substringAfterLast('/').take(120), Base64.decode(base64, Base64.DEFAULT))
}

/** The box's admin page (D185), from the engine's port on this phone. */
@OptIn(ExperimentalMaterial3Api::class)
@SuppressLint("SetJavaScriptEnabled")
@Composable
fun AdminPageScreen(m: AppModel, s: Screen.AdminPage, snack: @Composable () -> Unit) {
    val context = LocalContext.current
    val dark = dark(m.theme, isSystemInDarkTheme())
    var web by remember { mutableStateOf<WebView?>(null) }
    var picking by remember { mutableStateOf<ValueCallback<Array<Uri>>?>(null) }
    var saving by remember { mutableStateOf<ToSave?>(null) }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { r ->
        picking?.onReceiveValue(WebChromeClient.FileChooserParams.parseResult(r.resultCode, r.data))
        picking = null
    }
    val create = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { to ->
        val f = saving
        saving = null
        if (to == null || f == null) return@rememberLauncherForActivityResult
        val view = web
        thread(name = "tapkvm-save") {
            val r = runCatching { (context.contentResolver.openOutputStream(to) ?: error("The file cannot be written.")).use(f.write) }
            view?.post { m.say(r.fold({ "Saved." }, { "The file was not saved: ${it.message}" })) }
        }
    }
    BackHandler { web?.takeIf { it.canGoBack() }?.goBack() ?: m.back() }
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(s.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                navigationIcon = { IconButton(onClick = { m.back() }) { Icon(Icons.Outlined.Close, "Close the admin page") } },
                expandedHeight = 48.dp,
            )
        },
        snackbarHost = snack,
    ) { pad ->
        AndroidView(
            modifier = Modifier.padding(pad).imePadding().fillMaxSize().testTag("admin-page"),
            factory = { c ->
                forgetPages()
                // The page asks the web view for light or dark: the theme of the app, not of the phone.
                val look = if (dark) android.R.style.Theme_Material_NoActionBar else android.R.style.Theme_Material_Light_NoActionBar
                WebView(ContextThemeWrapper(c, look)).apply {
                    layoutParams = ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
                    settings.javaScriptEnabled = true
                    settings.domStorageEnabled = true
                    settings.allowFileAccess = false
                    settings.allowContentAccess = false
                    // The address is this phone's own: nothing to check with Google.
                    settings.safeBrowsingEnabled = false
                    fun offer(name: String, f: ToSave) {
                        saving = f
                        runCatching { create.launch(name) }.onFailure { m.say("This phone has no app to save files.") }
                    }
                    addJavascriptInterface(PageFiles { name, bytes -> post { offer(name, ToSave { it.write(bytes) }) } }, "tapkvmFiles")
                    webViewClient = object : WebViewClient() {
                        // Nothing but the page itself opens in here.
                        override fun shouldOverrideUrlLoading(v: WebView, r: WebResourceRequest) = !isOfPage(r.url.toString(), s.link)

                        // Android ended the page's process (memory): the app stays.
                        override fun onRenderProcessGone(v: WebView, d: RenderProcessGoneDetail): Boolean {
                            m.say("Android closed the admin page. Open it again.")
                            m.closePage()
                            return true
                        }
                    }
                    webChromeClient = object : WebChromeClient() {
                        override fun onShowFileChooser(v: WebView, done: ValueCallback<Array<Uri>>, p: FileChooserParams): Boolean {
                            picking?.onReceiveValue(null)
                            picking = done
                            return runCatching { pick.launch(p.createIntent()) }.onFailure { picking = null }.isSuccess
                        }
                    }
                    setDownloadListener { url, _, disposition, type, _ ->
                        if (url.startsWith("blob:")) {
                            evaluateJavascript("window.tapkvmFile(${org.json.JSONObject.quote(url)})", null)
                        } else if (isOfPage(url, s.link)) {
                            val cookie = CookieManager.getInstance().getCookie(url).orEmpty()
                            offer(URLUtil.guessFileName(url, disposition, type), ToSave { fetch(url, cookie, it) })
                        }
                    }
                    loadUrl(s.link)
                    web = this
                }
            },
            onRelease = {
                picking?.onReceiveValue(null)
                it.destroy()
                forgetPages()
            },
        )
    }
}

/** A download of the page, as the page itself would get it. */
private fun fetch(url: String, cookie: String, to: OutputStream) {
    val c = URL(url).openConnection() as HttpURLConnection
    try {
        c.setRequestProperty("Cookie", cookie)
        c.instanceFollowRedirects = false
        if (c.responseCode != 200) error("the box answered ${c.responseCode}")
        c.inputStream.use { it.copyTo(to) }
    } finally {
        c.disconnect()
    }
}

/** The web view keeps nothing of a page on this phone. */
private fun forgetPages() {
    CookieManager.getInstance().removeAllCookies(null)
    WebStorage.getInstance().deleteAllData()
}
