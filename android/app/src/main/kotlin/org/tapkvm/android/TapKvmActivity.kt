package org.tapkvm.android

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.database.ContentObserver
import android.graphics.drawable.ColorDrawable
import android.media.AudioManager
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.Settings
import android.util.Log
import android.view.InputDevice
import android.view.KeyEvent
import android.view.Surface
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
    private var speaker: SoundFocus? = null

    /** The surface of the viewer: the engine draws on it, and a snapshot copies it. */
    private var shown: Surface? = null
    private val toSurface: (Surface?) -> Unit = {
        shown = it
        Engine.surface(it)
    }

    /** Android's question for a permission of the person's choice. If Android shows none (denied twice), the answer opens its settings. */
    private val askOne = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (sawNoQuestion(granted, SystemClock.elapsedRealtime() - askedAt)) openAppSettings()
        checkPermits()
    }

    /** The same for notifications, before an update. Only an answer counts as asked: an install can
     *  close the app while the question shows. */
    private val askNotify = registerForActivityResult(ActivityResultContracts.RequestPermission()) {
        prefs.put(ASKED_NOTIFY, "yes")
        checkPermits()
    }
    private var askedAt = 0L

    /** Kiosk mode (D232): Android's question for the Home app, and its answer. */
    private val home by lazy { HomeApp(this) }
    private val askHome = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        if (!home.now) {
            home.offer(false)
            model.say("Kiosk mode is off: TapKVM is not the Home app.")
        }
        model.kiosk(home.now)
    }

    private fun setKiosk(on: Boolean) {
        val question = if (on) home.question() else null
        if (on && question == null) return model.say("This device has no Home app to change. Use Start after boot.")
        home.offer(on)
        if (question != null) askHome.launch(question) else model.kiosk(false)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Engine.start(filesDir.absolutePath, KeystoreSealer, Build.MODEL.orEmpty(), deviceWords())
        prefs = SharedPrefs(getSharedPreferences("tapkvm", MODE_PRIVATE))
        model = AppModel(Engine, background, prefs) { majorOf(WebView.getCurrentWebViewPackage()?.versionName) }
        // The first list of the decoders takes a moment. A stream that is faster starts in software.
        // Another version of Android can have a better decoder: the app then looks again.
        model.system = Build.FINGERPRINT
        background.run({ runCatching { limits(hardwareDecoder(videoDecoders()), model.wrongColours) }.getOrDefault("") }) { Engine.videoHardware(it) }
        model.askLocalNetwork = { ask(Permit.Nearby) }
        model.askPermit = ::ask
        model.androidSettings = ::openAppSettings
        model.askOverlay = { runCatching { startActivity(overlaySettings(this)) }.onFailure { model.say("This device has no page for this permission.") } }
        model.setKiosk = ::setKiosk
        // A small copy is sufficient to see its colours.
        model.lookAt = { done -> copyOf(shown, 32, 18) { b -> if (b != null) done(pixelsOf(b)) } }
        // The app's own update (D171): the APK goes to the cache, then to Android's installer.
        model.updateDir = File(cacheDir, "updates").absolutePath
        model.mayInstall = { packageManager.canRequestPackageInstalls() }
        model.installApk = { apk -> ApkInstaller.install(this, apk) }
        ApkInstaller.failed = { why -> runOnUiThread { model.installFailed(why) } }
        model.askNotifications = ::askNotifications
        // The sound of a stream: its volume keys, and room for calls and other apps (D226).
        volumeControlStream = AudioManager.STREAM_MUSIC
        speaker = SoundFocus(applicationContext) { f -> runOnUiThread { model.focus(f) } }.also {
            model.takeSpeaker = it::take
            model.leaveSpeaker = it::leave
        }
        // Snapshots and recordings of the viewer, in the gallery (D227).
        val gallery = Gallery(applicationContext)
        model.keepVideo = { gallery.keepVideo(File(it)) }
        model.keepPicture = { w, h, name, done ->
            copyOf(shown, w, h) { picture ->
                if (picture == null) {
                    done("Android gave no picture.")
                } else {
                    background.run({ runCatching { gallery.keepPicture(picture, name) }.exceptionOrNull() }) { e -> done(e?.let { it.message ?: it.javaClass.simpleName }) }
                }
            }
        }
        failed = model::failed
        route = WifiRoute(this) { line -> runOnUiThread { model.network = line } }.also { it.start() }
        model.phone = deviceWords()
        // After a restart (Android ended the app) or from Recents, the old link or share
        // comes back with the activity: it was handled the first time.
        val fromHistory = intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0
        if (savedInstanceState == null && !fromHistory) handle(intent)
        checkPermits()
        checkStart()
        if (savedInstanceState == null) {
            model.firstStart()
            // A link or a picture from another app comes first.
            if (model.sheet == null && intent.action == Intent.ACTION_MAIN) model.openDefault()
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
        speaker?.leave()
        speaker = null
        super.onDestroy()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        // The Home button in kiosk mode.
        if (intent.hasCategory(Intent.CATEGORY_HOME)) model.openDefault()
        handle(intent)
    }

    override fun onResume() {
        super.onResume()
        // Wi-Fi drops multicast replies unless an app holds this (boxes on this network).
        if (multicast == null) {
            multicast = getSystemService(WifiManager::class.java)?.createMulticastLock("tapkvm-nearby")?.apply { setReferenceCounted(false) }
        }
        multicast?.acquire()
        // The user can change the permissions in Android's settings while the app is away.
        checkPermits()
        checkStart()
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

    private fun checkStart() {
        model.overlay(Settings.canDrawOverlays(this))
        model.kiosk(home.now)
    }

    /** The keys of a real keyboard go to the source while this device controls it (D233). The phone's keyboard types into its field. */
    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        // Android also makes a key of these buttons of a mouse. The source has the button already.
        if (event.isFromSource(InputDevice.SOURCE_MOUSE) && (event.keyCode == KeyEvent.KEYCODE_BACK || event.keyCode == KeyEvent.KEYCODE_FORWARD) && model.stream.control) return true
        val soft = event.flags and KeyEvent.FLAG_SOFT_KEYBOARD != 0
        val pressed = event.action == KeyEvent.ACTION_DOWN
        val code = if (soft || !pressed && event.action != KeyEvent.ACTION_UP) null else hardKey(event.keyCode, event.scanCode)
        if (code != null && model.hardKey(code, pressed)) return true
        return super.dispatchKeyEvent(event)
    }

    override fun onWindowFocusChanged(has: Boolean) {
        super.onWindowFocusChanged(has)
        if (!has) model.keyboardLost()
    }

    /** What Android allows now. Nearby devices is a question from Android 17 only. */
    private fun checkPermits() {
        val asked = Permit.entries.filter { it != Permit.Nearby || localNetwork(Build.VERSION.SDK_INT, granted = false) == LocalNetwork.Off }
        model.permits(asked.associateWith { if (it == Permit.Updates) packageManager.canRequestPackageInstalls() else checkSelfPermission(nameOf(it)) == PackageManager.PERMISSION_GRANTED })
    }

    private fun ask(p: Permit) {
        if (p == Permit.Updates) {
            // The switch is on a page of Android's settings. onResume reads the answer.
            val page = Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.fromParts("package", packageName, null))
            runCatching { startActivity(page) }.onFailure { openAppSettings() }
            return
        }
        askedAt = SystemClock.elapsedRealtime()
        askOne.launch(nameOf(p))
    }

    private fun nameOf(p: Permit): String = when (p) {
        Permit.Nearby -> LOCAL_PERMISSION
        Permit.Notifications -> Manifest.permission.POST_NOTIFICATIONS
        Permit.Camera -> Manifest.permission.CAMERA
        Permit.Updates -> Manifest.permission.REQUEST_INSTALL_PACKAGES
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
        // A kiosk never comes back from the background: it looks for updates while it shows a box.
        LaunchedEffect(m.kiosk) {
            while (m.kiosk) {
                m.dailyCheck(System.currentTimeMillis())
                delay(RETRY_MS)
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
        requestedOrientation = orientationFor(m.screen, locked, portraitBefore[0], isComputer(this) || isInMultiWindowMode)
        // No picture of the remote screen or the sign-in in Recents (Android audit, D177).
        setRecentsScreenshotEnabled(recentsPictureAllowed(m.screen, m.sheet))
        when (val s = m.screen) {
            Screen.Boxes -> BoxesScreen(m, snack)
            is Screen.Viewer -> ViewerScreen(m, s, toSurface, snack)
            Screen.Settings -> SettingsScreen(m, version, snack)
            Screen.About -> AboutScreen(m, version, getString(R.string.project_repo), snack)
            Screen.Diagnostics -> DiagnosticsScreen(m, snack)
            is Screen.Permissions -> PermissionsScreen(m, s, snack)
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

/** The system, the model and the chip, for the diagnostics and for the details of this viewer on the box (D259). */
private fun deviceWords(): String =
    "Android ${Build.VERSION.RELEASE} (API ${Build.VERSION.SDK_INT}), ${Build.MANUFACTURER} ${Build.MODEL}, ${Build.SOC_MANUFACTURER} ${Build.SOC_MODEL}, ${Build.SUPPORTED_ABIS.firstOrNull().orEmpty()}"
