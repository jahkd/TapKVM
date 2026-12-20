package org.tapkvm.android

import android.content.Intent
import android.content.pm.ActivityInfo
import android.graphics.drawable.ColorDrawable
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.toArgb
import androidx.core.content.IntentCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import java.util.concurrent.Executors
import kotlinx.coroutines.delay

class TapKvmActivity : ComponentActivity() {
    private lateinit var model: AppModel
    private var multicast: WifiManager.MulticastLock? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Engine.start(filesDir.absolutePath, KeystoreSealer)
        model = AppModel(Engine, background, SharedPrefs(getSharedPreferences("tapkvm", MODE_PRIVATE)))
        handle(intent)
        val version = packageManager.getPackageInfo(packageName, 0).versionName ?: ""
        setContent {
            val dark = dark(model.theme, isSystemInDarkTheme())
            LaunchedEffect(dark) {
                val s = scheme(dark).background.toArgb()
                val bars = if (dark) SystemBarStyle.dark(s) else SystemBarStyle.light(s, s)
                enableEdgeToEdge(bars, bars)
                // The window behind the bars: its colour from the theme resources stays as it
                // was when the theme changes while the app is open.
                window.setBackgroundDrawable(ColorDrawable(s))
            }
            TapKvmTheme(model.theme) { App(model, version) }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handle(intent)
    }

    override fun onResume() {
        super.onResume()
        // Wi-Fi drops multicast replies unless an app holds this (boxes on this network).
        if (multicast == null) {
            multicast = getSystemService(WifiManager::class.java)?.createMulticastLock("tapkvm-nearby")?.apply { setReferenceCounted(false) }
        }
        multicast?.acquire()
        model.showing(true)
    }

    override fun onPause() {
        multicast?.release()
        model.showing(false)
        super.onPause()
    }

    /** A pairing link opened in TapKVM, or a picture or text shared to it. Handled once. */
    private fun handle(i: Intent?) {
        when (i?.action) {
            Intent.ACTION_VIEW -> i.data?.let { model.code(it.toString()) }
            Intent.ACTION_SEND -> {
                val picture = IntentCompat.getParcelableExtra(i, Intent.EXTRA_STREAM, Uri::class.java)
                val text = i.getCharSequenceExtra(Intent.EXTRA_TEXT)
                when {
                    picture != null -> readPicture(this, picture) { code -> if (code != null) model.code(code) }
                    text != null -> model.code(text.toString())
                }
            }
        }
        setIntent(Intent(Intent.ACTION_MAIN))
    }

    @Composable
    private fun App(m: AppModel, version: String) {
        val snacks = remember { SnackbarHostState() }
        val snack: @Composable () -> Unit = { SnackbarHost(snacks) }
        LaunchedEffect(m.note) {
            m.note?.let {
                snacks.showSnackbar(it)
                m.noteSeen()
            }
        }
        LaunchedEffect(m.screen) {
            while (true) {
                m.poll()
                delay(if (m.screen is Screen.Viewer) 250 else 1000)
            }
        }
        BackHandler(enabled = m.sheet != null || m.screen != Screen.Boxes || m.fullScreen) { m.back() }
        LaunchedEffect(m.fullScreen) {
            // Full screen hides the status and navigation bars; a swipe from the edge shows them for a moment.
            val bars = WindowCompat.getInsetsController(window, window.decorView)
            bars.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            if (m.fullScreen) bars.hide(WindowInsetsCompat.Type.systemBars()) else bars.show(WindowInsetsCompat.Type.systemBars())
        }
        when (val s = m.screen) {
            Screen.Boxes -> {
                requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
                BoxesScreen(m, snack)
            }
            is Screen.Viewer -> {
                requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_FULL_USER
                ViewerScreen(m, s, Engine::surface, snack)
            }
            Screen.Settings -> SettingsScreen(m, version)
        }
        SheetHost(m) { ScannerSheet(m) }
    }

    private companion object {
        private val pool = Executors.newCachedThreadPool()
        private val main = Handler(Looper.getMainLooper())
        val background = object : Runner {
            override fun <T> run(work: () -> T, done: (T) -> Unit) {
                pool.execute {
                    val r = work()
                    main.post { done(r) }
                }
            }
        }
    }
}

class SharedPrefs(private val p: android.content.SharedPreferences) : Prefs {
    override fun get(key: String, default: String): String = p.getString(key, default) ?: default
    override fun put(key: String, value: String) = p.edit().putString(key, value).apply()
}
