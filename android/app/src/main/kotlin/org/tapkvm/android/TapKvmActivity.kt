package org.tapkvm.android

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.database.ContentObserver
import android.graphics.drawable.ColorDrawable
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.Settings
import android.util.Log
import android.webkit.WebView
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.toArgb
import androidx.core.content.IntentCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import java.io.File
import java.util.concurrent.Executors
import kotlinx.coroutines.delay

class TapKvmActivity : ComponentActivity() {
    private lateinit var model: AppModel
    private var multicast: WifiManager.MulticastLock? = null
    private lateinit var prefs: SharedPrefs
    private var route: WifiRoute? = null

    /** Android's question for notifications. Only an answer counts as asked: an install can
     *  close the app while the question shows. */
    private val askNotify = registerForActivityResult(ActivityResultContracts.RequestPermission()) { prefs.put(ASKED_NOTIFY, "yes") }

    /** Android's question for Nearby devices (ACCESS_LOCAL_NETWORK, Android 17 and newer). */
    private val askLocal = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (sawNoQuestion(granted, SystemClock.elapsedRealtime() - askedAt)) openAppSettings()
        checkLocalNetwork()
    }
    private var askedAt = 0L

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Engine.start(filesDir.absolutePath, KeystoreSealer, Build.MODEL.orEmpty())
        // The first list of the decoders takes a moment. A stream that is faster starts in software.
        background.run({ runCatching { limits(hardwareDecoder(videoDecoders())) }.getOrDefault("") }) { Engine.videoHardware(it) }
        prefs = SharedPrefs(getSharedPreferences("tapkvm", MODE_PRIVATE))
        model = AppModel(Engine, background, prefs) { majorOf(WebView.getCurrentWebViewPackage()?.versionName) }
        model.askLocalNetwork = ::askLocalNetwork
        // The app's own update (D171): the APK goes to the cache, then to Android's installer.
        model.updateDir = File(cacheDir, "updates").absolutePath
        model.mayInstall = { packageManager.canRequestPackageInstalls() }
        model.installApk = { apk -> ApkInstaller.install(this, apk) }
        ApkInstaller.failed = { why -> runOnUiThread { model.installFailed(why) } }
        model.askNotifications = ::askNotifications
        failed = model::failed
        route = WifiRoute(this) { line -> runOnUiThread { model.network = line } }.also { it.start() }
        model.phone = "Android ${Build.VERSION.RELEASE} (API ${Build.VERSION.SDK_INT}), ${Build.MANUFACTURER} ${Build.MODEL}"
        // After a restart (Android ended the app) or from Recents, the old link or share
        // comes back with the activity: it was handled the first time.
        val fromHistory = intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0
        if (savedInstanceState == null && !fromHistory) handle(intent)
        // The boxes on this network need it: ask at the first start, not at the first failure.
        checkLocalNetwork()
        if (savedInstanceState == null && model.localNetwork == LocalNetwork.Off && prefs.get(ASKED_LOCAL, "") != "yes") {
            prefs.put(ASKED_LOCAL, "yes")
            askLocalNetwork()
        }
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

    override fun onDestroy() {
        route?.stop()
        route = null
        super.onDestroy()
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
        // The user can change the permission in Android's settings while the app is away.
        checkLocalNetwork()
        model.showing(true)
    }

    override fun onStart() {
        super.onStart()
        ApkInstaller.visible = true
        model.started()
        model.dailyCheck(System.currentTimeMillis())
    }

    override fun onStop() {
        // In the background: give back control and stop the stream (Android audit, D177).
        ApkInstaller.visible = false
        model.stopped()
        super.onStop()
    }

    /** Android 13 and newer: the notification after an update needs this. Asked once. */
    private fun askNotifications() {
        if (checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED) return
        if (prefs.get(ASKED_NOTIFY, "") == "yes") return
        askNotify.launch(Manifest.permission.POST_NOTIFICATIONS)
    }

    override fun onPause() {
        multicast?.release()
        model.showing(false)
        super.onPause()
    }

    private fun checkLocalNetwork() {
        val sdk = Build.VERSION.SDK_INT
        model.localNetwork(localNetwork(sdk, sdk < LOCAL_NETWORK_SDK || checkSelfPermission(LOCAL_PERMISSION) == PackageManager.PERMISSION_GRANTED))
    }

    /** Android's question. If Android shows none (denied twice), the answer opens its settings. */
    private fun askLocalNetwork() {
        if (Build.VERSION.SDK_INT < LOCAL_NETWORK_SDK) return
        askedAt = SystemClock.elapsedRealtime()
        askLocal.launch(LOCAL_PERMISSION)
    }

    private fun openAppSettings() {
        startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)))
    }

    /** A pairing link opened in TapKVM, or a picture or text shared to it. Handled once. */
    private fun handle(i: Intent?) {
        when (i?.action) {
            // From another app or a web page: the sheet asks to check the code first.
            Intent.ACTION_VIEW -> i.data?.let { model.code(it.toString(), fromOtherApp = true) }
            Intent.ACTION_SEND -> {
                val picture = IntentCompat.getParcelableExtra(i, Intent.EXTRA_STREAM, Uri::class.java)
                val text = i.getCharSequenceExtra(Intent.EXTRA_TEXT)
                when {
                    // Only a shared file (content://): never a path of TapKVM's own (file://).
                    picture != null && picture.scheme == "content" -> readPicture(this, picture) { code -> if (code != null) model.code(code, fromOtherApp = true) }
                    text != null -> model.code(text.toString(), fromOtherApp = true)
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
        // The side of the screen when the viewer opens (before it turns), for the screens after it (D169).
        val portraitBefore = remember { booleanArrayOf(resources.configuration.orientation != Configuration.ORIENTATION_LANDSCAPE) }
        val lastScreen = remember { arrayOfNulls<Screen>(1) }
        if (m.screen is Screen.Viewer && lastScreen[0] !is Screen.Viewer) {
            portraitBefore[0] = resources.configuration.orientation != Configuration.ORIENTATION_LANDSCAPE
        }
        lastScreen[0] = m.screen
        val locked = rotationLocked()
        requestedOrientation = orientationFor(m.screen, locked, portraitBefore[0])
        // No picture of the remote screen or the sign-in in Recents (Android audit, D177).
        setRecentsScreenshotEnabled(recentsPictureAllowed(m.screen, m.sheet))
        when (val s = m.screen) {
            Screen.Boxes -> BoxesScreen(m, snack)
            is Screen.Viewer -> ViewerScreen(m, s, Engine::surface, snack)
            Screen.Settings -> SettingsScreen(m, version, snack)
            Screen.About -> AboutScreen(m, version, getString(R.string.project_repo), snack)
            Screen.Diagnostics -> DiagnosticsScreen(m, snack)
            is Screen.AdminPage -> AdminPageScreen(m, s, snack)
        }
        SheetHost(m) { ScannerSheet(m) }
    }

    /** Whether the rotation lock is on, followed while the app shows (the quick settings tile). */
    @Composable
    private fun rotationLocked(): Boolean {
        fun now() = Settings.System.getInt(contentResolver, Settings.System.ACCELEROMETER_ROTATION, 1) == 0
        var locked by remember { mutableStateOf(now()) }
        DisposableEffect(Unit) {
            val watch = object : ContentObserver(main) {
                override fun onChange(self: Boolean) {
                    locked = now()
                }
            }
            contentResolver.registerContentObserver(Settings.System.getUriFor(Settings.System.ACCELEROMETER_ROTATION), false, watch)
            locked = now()
            onDispose { contentResolver.unregisterContentObserver(watch) }
        }
        return locked
    }

    private companion object {
        const val LOCAL_PERMISSION = Manifest.permission.ACCESS_LOCAL_NETWORK
        const val ASKED_LOCAL = "asked-local-network"
        const val ASKED_NOTIFY = "asked-notifications"
        private val pool = Executors.newCachedThreadPool()
        private val main = Handler(Looper.getMainLooper())
        /** The model, to hear of a task that failed (set in onCreate). */
        var failed: (String) -> Unit = {}
        val background = object : Runner {
            override fun <T> run(work: () -> T, done: (T) -> Unit) {
                pool.execute {
                    // An error from the engine (a JNI exception) must not end the app or
                    // leave a sheet waiting for ever.
                    val r = try {
                        Result.success(work())
                    } catch (e: Throwable) {
                        Log.w("TapKVM", "background task: $e")
                        Result.failure(e)
                    }
                    main.post { r.fold(done) { failed("Something went wrong: ${it.message ?: it.javaClass.simpleName}") } }
                }
            }
        }
    }
}

class SharedPrefs(private val p: android.content.SharedPreferences) : Prefs {
    override fun get(key: String, default: String): String = p.getString(key, default) ?: default
    override fun put(key: String, value: String) = p.edit().putString(key, value).apply()
}
