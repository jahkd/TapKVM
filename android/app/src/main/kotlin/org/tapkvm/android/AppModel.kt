package org.tapkvm.android

import android.content.pm.ActivityInfo
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.time.LocalDateTime

/** Runs network work off the main thread and hands the result back on it. Tests run it at once. */
interface Runner {
    fun <T> run(work: () -> T, done: (T) -> Unit)
}

/** Settings kept on this phone (SharedPreferences; a map in tests). */
interface Prefs {
    fun get(key: String, default: String): String
    fun put(key: String, value: String)
}

enum class Theme(val label: String) { Auto("Auto"), Light("Light"), Dark("Dark") }

/** How the picture fills its place. */
enum class Fit(val label: String) {
    Stretch("Stretch to window"),
    Whole("Fit to window"),
    Crop("Fill window (crop)"),
    Actual("Actual size (1:1)"),
}

/** The saved choice [name], or [default] for a name that this version does not know (saved by a newer one). */
inline fun <reified T : Enum<T>> named(name: String, default: T): T = enumValues<T>().find { it.name == name } ?: default

sealed interface Screen {
    data object Boxes : Screen
    data class Viewer(val address: String, val name: String) : Screen
    data object Settings : Screen
    data object About : Screen
    data object Diagnostics : Screen

    /** What Android allows the app (D228). [first]: before the first use, with the reasons. */
    data class Permissions(val first: Boolean) : Screen

    /** The admin page of a box; [from]: the screen it was opened on. */
    data class AdminPage(val address: String, val name: String, val link: String, val from: Screen) : Screen {
        override fun toString() = "AdminPage($name)"
    }
}

/** What the app asks a box about its admin page (D185). */
enum class PageAsk { Open, TurnOn, TurnOff }

/**
 * The orientation the activity asks for on [screen] (an `ActivityInfo.SCREEN_ORIENTATION_*` value, D169).
 * The viewer is always landscape, also when the rotation lock is on; the sensor picks which side is up.
 * The other screens follow the phone. With the rotation lock on they keep the side they had before the
 * viewer ([portraitBefore]): Android moves the locked rotation to landscape while the viewer shows.
 * In a window of a computer ([window]), the app asks for nothing: a new side changes the size of the window (D236).
 */
fun orientationFor(screen: Screen, rotationLocked: Boolean, portraitBefore: Boolean, window: Boolean = false): Int = when {
    window -> ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
    screen is Screen.Viewer -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
    !rotationLocked -> ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
    portraitBefore -> ActivityInfo.SCREEN_ORIENTATION_USER_PORTRAIT
    else -> ActivityInfo.SCREEN_ORIENTATION_USER_LANDSCAPE
}

sealed interface Sheet {
    /** First contact: the certificate to accept. `contact` is null while the box is asked. */
    data class Trust(val address: String, val contact: Result<Contact>?) : Sheet
    data class SignIn(val address: String, val name: String, val busy: Boolean = false, val error: String? = null) : Sheet
    data class Pair(val text: String, val link: PairLink, val busy: Boolean = false, val error: String? = null, val fromOtherApp: Boolean = false, val number: Int = 0) : Sheet
    data class Edit(val address: String, val name: String, val tunnel: Boolean, val error: String? = null) : Sheet
    data class Remove(val address: String, val name: String) : Sheet
    /** Add a box by its address. */
    data object Add : Sheet

    /** The admin page of a box: open it, and its switch (D185). */
    data class Page(val address: String, val name: String, val error: String? = null) : Sheet

    /** The check of the box before [ask]: the authenticator [code], or the password. It closes to [from]. */
    data class PageConfirm(val address: String, val name: String, val ask: PageAsk, val code: Boolean, val busy: Boolean = false, val error: String? = null, val from: Page? = null) : Sheet
    data object Scan : Sheet
    data object More : Sheet
    data object Keys : Sheet
    data object TypeText : Sheet
    data object PictureSize : Sheet
    data object VideoDecoding : Sheet

    /** Which box opens at the start (D232). */
    data object DefaultBox : Sheet
    data object Sound : Sheet

    /** What the open box can know about this device (D263). */
    data object ShareDiagnostics : Sheet
    data object StreamQuality : Sheet
    data object MouseType : Sheet
    data object Macros : Sheet
    data object Power : Sheet
    data object Details : Sheet
    data object Gestures : Sheet

    /** A question before something that the source feels at once. */
    data class Ask(val title: String, val text: String, val ok: String, val then: () -> Unit) : Sheet
}

/** The app's own update (D171). */
sealed interface UpdateState {
    data object Idle : UpdateState
    data object Checking : UpdateState
    data object Current : UpdateState
    data class Found(val version: String) : UpdateState
    data class Downloading(val version: String) : UpdateState
    /** Downloaded and checked: the install waits until no viewer and no sheet is open. */
    data class Ready(val version: String) : UpdateState
    data class Installing(val version: String) : UpdateState
    data class Failed(val reason: String) : UpdateState
}

/** The setting that says that the page of the first start was shown. */
const val PERMISSIONS_SEEN = "permissions-seen"

const val DAY_MS = 24L * 60 * 60 * 1000

/** How often the app looks at the first pictures of the video hardware, and after how many polls (4 a second) each. */
const val LOOKS = 16
const val LOOK_EACH = 4

/** After an automatic check that failed (no network), the next one waits this long. */
const val RETRY_MS = 60L * 60 * 1000

/**
 * Whether Android may keep a picture of the app for Recents: not of the remote screen
 * or an admin page, and not of the sheets with a password (Android audit, D177).
 */
fun recentsPictureAllowed(screen: Screen, sheet: Sheet?): Boolean = 
    screen !is Screen.Viewer && screen !is Screen.AdminPage && sheet !is Sheet.SignIn && sheet !is Sheet.PageConfirm

/**
 * The app's state and what each tap does. No Android views here: the screens
 * (Screens.kt) draw this, and the JVM tests drive it with a fake engine.
 */
class AppModel(
    private val engine: EngineApi,
    private val runner: Runner,
    private val prefs: Prefs,
    /** The version of Android System WebView now; 0 without one. */
    private val webView: () -> Int = { WEB_VIEW_MIN },
) {
    var screen: Screen by mutableStateOf(Screen.Boxes)
        private set
    private var openSheet: Sheet? by mutableStateOf(null)
    var sheet: Sheet?
        get() = openSheet
        private set(next) {
            val p = openSheet as? Sheet.Pair
            // The person does not wait for this pairing any more: its answer must not add the box.
            if (p != null && p.busy && (next as? Sheet.Pair)?.number != p.number) engine.newPairing()
            openSheet = next
        }
    var boxes: List<SavedBox> by mutableStateOf(emptyList())
        private set
    var nearby: List<Found> by mutableStateOf(emptyList())
        private set
    var stream: StreamInfo by mutableStateOf(StreamInfo())
        private set

    /** A short message under the list or over the picture. */
    var note: String? by mutableStateOf(null)
        private set
    var refreshing: Boolean by mutableStateOf(false)
        private set
    var theme: Theme by mutableStateOf(named(prefs.get("theme", ""), Theme.Auto))
        private set
    var fit: Fit by mutableStateOf(named(prefs.get("fit", ""), Fit.Stretch))
        private set
    var decoding: Decoding by mutableStateOf(named(prefs.get("decoding", ""), Decoding.Automatic))
        private set
    val decodingHint: String = decodingHint(engine.automaticUsesHardware())

    /** The number of the surface of the viewer: with another number, the viewer makes a new one (D215). */
    var surface: Int by mutableStateOf(0)
        private set
    var statistics: Boolean by mutableStateOf(false)
        private set
    var fullScreen: Boolean by mutableStateOf(false)
        private set

    /** Nearby devices (Android 17): without it the boxes on this network cannot be reached. */
    var localNetwork: LocalNetwork by mutableStateOf(LocalNetwork.Allowed)
        private set

    /** The permissions that this Android has a question for, and whether each is allowed. */
    var permits: Map<Permit, Boolean> by mutableStateOf(emptyMap())
        private set

    /** Shows Android's question, or its settings when Android shows none (set by the activity). */
    var askPermit: (Permit) -> Unit = {}

    /** Opens the page of the app in Android's settings (set by the activity). */
    var androidSettings: () -> Unit = {}

    /** The permissions as Android has them now: at the start, and each time the app comes back. */
    fun permits(now: Map<Permit, Boolean>) {
        permits = now
        localNetwork(if (now[Permit.Nearby] == false) LocalNetwork.Off else LocalNetwork.Allowed)
        if (now[Permit.Updates] == true) installAllowed()
    }

    /** The first start: say what the permissions are for, before Android asks (D228). */
    fun firstStart() {
        if (screen == Screen.Boxes && firstPageNeeded(prefs.get(PERMISSIONS_SEEN, "") == "yes", permits)) screen = Screen.Permissions(first = true)
    }

    fun permissionsSeen() {
        prefs.put(PERMISSIONS_SEEN, "yes")
        screen = Screen.Boxes
        engine.watch(true)
    }

    /** Shows Android's question, or its settings, for Nearby devices (set by the activity). */
    var askLocalNetwork: () -> Unit = {}

    /** Modifier keys held for the next key (Ctrl, Alt, Shift, Win). */
    var sticky: Set<String> by mutableStateOf(emptySet())
        private set

    /** The sound of the open stream. Each box keeps its own volume and mute (D226). */
    var muted: Boolean by mutableStateOf(false)
        private set
    var volume: Int by mutableStateOf(100)
        private set

    /**
     * An admin of the open box can see what this device is and how the stream plays (D259). Only after
     * the person allows it, for each box (D263). The choice of 1.7.1 for all boxes does not count.
     */
    var shareDetails: Boolean by mutableStateOf(false)
        private set

    private fun shareKey(address: String) = "diagnostics ${addressKey(address)}"

    private fun shareOf(address: String) {
        shareDetails = prefs.get(shareKey(address), "") == "yes"
        engine.shareDetails(shareDetails)
    }

    fun chooseShareDetails(on: Boolean) {
        val v = screen as? Screen.Viewer ?: return
        shareDetails = on
        prefs.put(shareKey(v.address), if (on) "yes" else "")
        engine.shareDetails(on)
    }

    /** Ask Android for the speaker, and give it back (set by the activity). */
    var takeSpeaker: () -> Boolean = { true }
    var leaveSpeaker: () -> Unit = {}
    private var hasSpeaker = false

    init {
        engine.videoDecoding(decoding.name)
    }

    private fun fitKey(address: String) = "fit ${addressKey(address)}"
    private fun soundKey(address: String) = "sound ${addressKey(address)}"

    /** The volume and the mute of the box, before its stream opens. */
    private fun soundOf(address: String) {
        val kept = prefs.get(soundKey(address), "").split(' ')
        volume = kept[0].toIntOrNull()?.coerceIn(0, 100) ?: 100
        muted = "muted" in kept
        playSound()
    }

    private fun keepSound() {
        val v = screen as? Screen.Viewer ?: return
        prefs.put(soundKey(v.address), if (muted) "$volume muted" else "$volume")
    }

    private fun playSound() = engine.sound(!muted && volume > 0, volume)

    fun toggleMute() {
        muted = !muted
        // Sound at volume 0 is no sound.
        if (!muted && volume == 0) volume = 50
        if (muted) giveSpeakerBack()
        playSound()
        keepSound()
    }

    /** The slider. While it moves ([done] is false), the choice is not saved. */
    fun changeVolume(to: Int, done: Boolean) {
        volume = to.coerceIn(0, 100)
        muted = false
        playSound()
        if (done) keepSound()
    }

    /** Android changed who can play. */
    fun focus(f: Focus) {
        if (!hasSpeaker) return
        when (f) {
            Focus.Gained -> playSound()
            Focus.Paused -> engine.sound(false, volume)
            Focus.Lost -> quiet("Another app plays now. The sound of the box is muted.")
            Focus.Unplugged -> quiet("The headphones are out. The sound of the box is muted.")
        }
    }

    /** Muted for this stream only: the choice of the user is not changed. */
    private fun quiet(why: String) {
        giveSpeakerBack()
        muted = true
        playSound()
        note = why
    }

    private fun giveSpeakerBack() {
        if (hasSpeaker) leaveSpeaker()
        hasSpeaker = false
    }

    /** The app takes the speaker only when the box really sends sound: a silent stream does not stop music. */
    private fun followSound() {
        if (stream.playing && !muted && !hasSpeaker) {
            hasSpeaker = takeSpeaker()
            if (!hasSpeaker) quiet("The phone is in use for a call. The sound of the box is muted.")
        }
    }

    /** Copies a complete recording to the gallery (set by the activity). Throws when that does not work. */
    var keepVideo: (String) -> Unit = {}

    /** Saves what the viewer shows: its width, its height, a name, and then the reason or null (set by the activity). */
    var keepPicture: (Int, Int, String, (String?) -> Unit) -> Unit = { _, _, _, _ -> }

    /** The time of this phone, for the names of files. */
    var now: () -> LocalDateTime = LocalDateTime::now

    /** The picture of the box as a file (D227). */
    fun snapshot() {
        sheet = null
        if (stream.width == 0 || stream.height == 0) {
            note = "No picture to save yet."
            return
        }
        keepPicture(stream.width, stream.height, captureName(now())) { why ->
            note = why?.let { "The snapshot is not saved: $it" } ?: "Snapshot saved in $PICTURES."
        }
    }

    fun toggleRecording() {
        sheet = null
        if (stream.recording != null) {
            keepRecordings()
            return
        }
        val err = engine.record(captureName(now()))
        if (err.isNotEmpty()) note = err else poll()
    }

    /** End the recording, and copy what is complete to the gallery. What does not go there stays for the next time.
     *  [why]: it ended by itself. */
    private fun keepRecordings(why: String = "") {
        stream = stream.copy(recording = null)
        runner.run({
            val r = Json.recorded(engine.stopRecording())
            r to r.files.mapNotNull { f -> runCatching { keepVideo(f) }.exceptionOrNull() }.firstOrNull()
        }) { (r, failed) ->
            val quiet = if (r.sound == false) " (no sound came)" else ""
            when {
                failed != null -> note = "The recording is not in the gallery yet: ${failed.message ?: failed.javaClass.simpleName}. TapKVM tries again at its next start."
                r.error.isNotEmpty() -> note = r.error
                r.files.isNotEmpty() -> note = "$why Recording saved in $MOVIES$quiet.".trim()
            }
        }
    }

    /** Read the saved boxes and the boxes found again (each second while the list shows). */
    fun poll() {
        boxes = Json.boxes(engine.boxes())
        val saved = boxes.map { addressKey(it.address) }.toSet()
        nearby = Json.found(engine.nearby()).filter { addressKey(it.address) !in saved }
        if (screen is Screen.Viewer) {
            val recorded = stream.recording != null
            val had = stream.control
            stream = Json.stream(engine.stream())
            surface = stream.surface
            if (stream.say.isNotEmpty()) note = stream.say
            if (had && !stream.control) down.clear()
            lookAtPicture()
            keepKioskOpen()
            // It ended by itself, for example on a full phone: the message says why, and what is there is kept.
            if (recorded && stream.recording == null) keepRecordings(stream.say)
            followSound()
        }
        (sheet as? Sheet.Page)?.let(::followBox)
        installReady()
    }

    fun showing(on: Boolean) = engine.watch(on && screen == Screen.Boxes)

    /** The permission as Android has it now. Once allowed, the search for boxes starts again. */
    fun localNetwork(now: LocalNetwork) {
        val was = localNetwork
        localNetwork = now
        if (now == LocalNetwork.Allowed && was != LocalNetwork.Allowed) engine.refresh()
    }

    /** An error, with the reason added while Android blocks the local network and the box is on it. */
    private fun why(address: String, err: String): String =
        if (localNetwork == LocalNetwork.Allowed || !isLocalAddress(address)) err
        else if (err.trimEnd().endsWith(".") || err.trimEnd().endsWith("!") || err.trimEnd().endsWith("?")) "${err.trimEnd()} $LOCAL_NETWORK_OFF"
        else "${err.trimEnd()}. $LOCAL_NETWORK_OFF"

    fun refresh() {
        refreshing = true
        engine.refresh()
        runner.run({ Thread.sleep(700) }) { refreshing = false }
    }

    // ------------------------------------------------------------ adding a box

    /** Add by address: ask the box for its certificate, then show it to accept. */
    fun add(address: String) {
        val a = address.trim()
        if (a.isEmpty()) return
        sheet = null
        if (boxes.any { addressKey(it.address) == addressKey(a) }) {
            note = "This box is already on the list."
            return
        }
        sheet = Sheet.Trust(a, null)
        runner.run({ Json.contact(engine.contact(a)) }) { r ->
            val shown = r.recoverCatching {
                val err = why(a, it.message ?: "The box did not answer.")
                // The engine refuses an address on the internet and says so. Another failure of a
                // name that is not local gets the hint too (D176).
                throw IllegalStateException(if (isLocalAddress(a) || "pairing code" in err) err else "${err.trimEnd().trimEnd('.')}. $USE_PAIRING_CODE")
            }
            if ((sheet as? Sheet.Trust)?.address == a) sheet = Sheet.Trust(a, shown)
        }
    }

    fun accept() {
        val t = sheet as? Sheet.Trust ?: return
        val c = t.contact?.getOrNull() ?: return
        if (c.differs) return
        val refused = engine.trust(t.address, c.name, c.fingerprint)
        if (refused.isNotEmpty()) {
            // A saved box with another certificate: never trusted again from here (D177).
            sheet = null
            note = refused
            return
        }
        poll()
        note = "${c.name} added and its certificate pinned. Sign in next."
        sheet = Sheet.SignIn(t.address, c.name)
    }

    fun signInLater(address: String, name: String) {
        sheet = Sheet.SignIn(address, name)
    }

    fun signIn(user: String, password: String, code: String) {
        val s = sheet as? Sheet.SignIn ?: return
        if (s.busy || user.isBlank() || password.isEmpty()) return
        sheet = s.copy(busy = true, error = null)
        runner.run({ engine.signIn(s.address, user.trim(), password, code.trim()) }) { err -> signedIn(s, err) }
    }

    /** Sign in with the 6 digits of a pairing code, in place of a name and a password. */
    fun pairCode(code: String) {
        val s = sheet as? Sheet.SignIn ?: return
        if (s.busy || code.length != 6) return
        sheet = s.copy(busy = true, error = null)
        runner.run({ engine.pairCode(s.address, code) }) { err -> signedIn(s, err) }
    }

    private fun signedIn(s: Sheet.SignIn, err: String) {
        if ((sheet as? Sheet.SignIn)?.address != s.address) return
        if (err.isEmpty()) {
            sheet = null
            note = "Signed in to ${s.name}."
            poll()
        } else {
            sheet = s.copy(busy = false, error = why(s.address, err))
        }
    }

    // ------------------------------------------------------------ the start (D232)

    /** The box that opens at the start, by [idOf]; "" for none. */
    private var defaultId: String by mutableStateOf(prefs.get(DEFAULT_BOX, ""))
    val defaultBox: SavedBox? get() = boxes.firstOrNull { defaultId.isNotEmpty() && idOf(it) == defaultId }

    fun chooseDefault(b: SavedBox?) {
        defaultId = b?.let(::idOf) ?: ""
        prefs.put(DEFAULT_BOX, defaultId)
        if (sheet == Sheet.DefaultBox) sheet = null
    }

    /** At the start of the app, and at the Home button in kiosk mode: the default box, full screen. It only shows: a tap takes control. */
    fun openDefault() {
        poll()
        val b = defaultBox ?: return
        if ((screen as? Screen.Viewer)?.address == b.address || screen is Screen.Permissions) return
        if (screen is Screen.Viewer) back()
        if (screen is Screen.AdminPage) closePage()
        sheet = null
        screen = Screen.Boxes
        open(b)
        if (screen is Screen.Viewer) {
            fullScreen = true
            dock = true
            touchDock()
        }
    }

    /** What the person chose, and whether Android allows it (*Display over other apps*). */
    private var afterBoot: Boolean by mutableStateOf(prefs.get(START_AFTER_BOOT, "") == "yes")
    private var overlay: Boolean by mutableStateOf(false)
    val startsAfterBoot: Boolean get() = afterBoot && overlay

    /** Opens the page of Android with that permission (set by the activity). */
    var askOverlay: () -> Unit = {}

    fun overlay(allowed: Boolean) {
        overlay = allowed
    }

    fun chooseStartAfterBoot(on: Boolean) {
        afterBoot = on
        prefs.put(START_AFTER_BOOT, if (on) "yes" else "")
        if (on && !overlay) askOverlay()
    }

    /** TapKVM is the Home app of this device now. */
    var kiosk: Boolean by mutableStateOf(false)
        private set

    /** Asks Android to make TapKVM the Home app, or gives that back (set by the activity). */
    var setKiosk: (Boolean) -> Unit = {}

    fun chooseKiosk(on: Boolean) = setKiosk(on)

    /** Android's answer, and how it is each time the app comes back. */
    fun kiosk(now: Boolean) {
        kiosk = now
        prefs.put(KIOSK, if (now) "yes" else "")
    }

    /** Since when the stream of a kiosk is over. */
    private var endedAt: LocalDateTime? = null

    /** Nobody is there to tap *Reconnect* on a kiosk: the stream opens again after half a minute. */
    private fun keepKioskOpen() {
        if (!kiosk || stream.ended == null || sheet != null) {
            endedAt = null
            return
        }
        val since = endedAt ?: now().also { endedAt = it }
        if (now().isBefore(since.plusSeconds(30))) return
        endedAt = null
        reconnect()
    }

    // ------------------------------------------------------------ wrong colours of the video hardware (D244)

    /** Gives a small copy of the picture in the viewer (set by the activity). */
    var lookAt: ((IntArray) -> Unit) -> Unit = {}

    /** This Android, exactly (set by the activity). */
    var system = ""
    private var looks = 0

    /** The hardware showed wrong colours on this Android before: its pictures come through memory. */
    val wrongColours: Boolean get() = system.isNotEmpty() && prefs.get("video-memory", "") == system

    /** Some video hardware says that all is well and shows wrong colours. The first seconds of a stream show it. */
    private fun lookAtPicture() {
        if (!stream.hardware || looks >= LOOKS * LOOK_EACH) return
        if (++looks % LOOK_EACH != 0) return
        lookAt { screen ->
            when (engine.look(screen)) {
                "memory" -> prefs.put("video-memory", system)
                "software" -> if (decoding != Decoding.Software) {
                    chooseDecoding(Decoding.Software)
                    note = "The video hardware of this device shows wrong colours. TapKVM now decodes the picture in software. You can change it in Settings."
                }
            }
        }
    }

    // ------------------------------------------------------------ pairing

    fun scan() {
        sheet = Sheet.Scan
    }

    /** A code from the camera, a picture, a shared text or a tapped link. */
    // ------------------------------------------------------------ the app's own update (D171)

    var update: UpdateState by mutableStateOf(UpdateState.Idle)
        private set

    /** Install updates without a question (on by default); the check still runs when off. */
    var autoUpdate: Boolean by mutableStateOf(prefs.get("auto-update", "true") == "true")
        private set

    /** Where the APK is downloaded (the app's cache; set by the activity). */
    var updateDir: String = ""

    /** Asks for the notification permission, for the notice after an update (set by the activity). */
    var askNotifications: () -> Unit = {}

    /** Whether Android lets the app install updates now (set by the activity). */
    var mayInstall: () -> Boolean = { true }

    /** Hands the checked APK to Android's installer (set by the activity). */
    var installApk: (String) -> Unit = {}

    /** The checked APK and its version, until [installReady] hands it over. */
    private var ready: Pair<String, String>? = null

    fun chooseAutoUpdate(on: Boolean) {
        autoUpdate = on
        prefs.put("auto-update", on.toString())
    }

    /**
     * At the start and when the app comes back: one automatic check a day. A check that
     * failed is tried again after [RETRY_MS]. With automatic installs off, it only tells.
     */
    fun dailyCheck(nowMs: Long) {
        fun recent(key: String, span: Long): Boolean {
            val at = prefs.get(key, "0").toLongOrNull() ?: 0L
            return at != 0L && nowMs >= at && nowMs - at < span
        }
        if (recent("update-checked", DAY_MS) || recent("update-tried", RETRY_MS)) return
        prefs.put("update-tried", nowMs.toString())
        check(asked = false) { prefs.put("update-checked", nowMs.toString()) }
    }

    /** Ask GitHub for a newer release; [asked]: the button (download and install at once). */
    fun checkForUpdate(asked: Boolean) = check(asked) {}

    private fun check(asked: Boolean, answered: () -> Unit) {
        if (update == UpdateState.Checking || update is UpdateState.Downloading) return
        askInstall = asked
        // An update that waits for the viewer or a sheet to close needs no second download.
        if (ready != null) return installReady()
        if (asked) askNotifications()
        update = UpdateState.Checking
        // A failure of the engine call itself must not leave the state at Checking.
        runner.run({ runCatching { Json.updateFound(engine.updateFind()).getOrThrow() } }) { r ->
            r.fold(
                onFailure = {
                    val why = it.message ?: "The check failed."
                    update = UpdateState.Failed(why)
                    if (asked) note = why
                },
                onSuccess = { version ->
                    answered()
                    when {
                        version.isEmpty() -> {
                            update = UpdateState.Current
                            if (asked) note = "TapKVM is up to date."
                        }
                        // Android's own settings page opens only after the button.
                        !asked && (!autoUpdate || !mayInstall()) -> {
                            update = UpdateState.Found(version)
                            note = if (autoUpdate) {
                                "TapKVM $version is available. Android does not let TapKVM install it: open Settings, then Permissions, and allow Install updates."
                            } else {
                                "TapKVM $version is available. To install it, open Settings and select Check for updates."
                            }
                        }
                        else -> download(version)
                    }
                },
            )
        }
    }

    /** The next [installReady] may open Android's page for the permission: a person selected the button. */
    private var askInstall = false

    /** Android lets the app install updates now: go on with the one that waited for it (D243). */
    private fun installAllowed() {
        val found = update as? UpdateState.Found
        when {
            ready != null -> installReady()
            found != null && autoUpdate -> download(found.version)
        }
    }

    private fun download(version: String) {
        update = UpdateState.Downloading(version)
        runner.run({ runCatching { Json.updatePath(engine.updateDownload(updateDir)).getOrThrow() } }) { r ->
            r.fold(
                onSuccess = {
                    ready = it to version
                    update = UpdateState.Ready(version)
                    installReady()
                },
                onFailure = {
                    val why = it.message ?: "The download failed."
                    update = UpdateState.Failed(why)
                    note = why
                },
            )
        }
    }

    /**
     * Hand the checked APK to Android's installer. Android closes the app while it installs:
     * never in the middle of a stream or of a form. [poll] calls this until it is done.
     */
    private fun installReady() {
        val (path, version) = ready ?: return
        // A kiosk always shows a box: it installs at night.
        val night = kiosk && screen is Screen.Viewer && now().hour in 3..4 && stream.recording == null
        if (!night && (screen is Screen.Viewer || screen is Screen.AdminPage) || sheet != null) return
        if (!mayInstall()) {
            if (askInstall) {
                askInstall = false
                note = "Allow TapKVM to install updates. The update then continues by itself."
                askPermit(Permit.Updates)
            }
            return
        }
        // The notice after the install needs the permission; the activity asks once.
        askNotifications()
        ready = null
        update = UpdateState.Installing(version)
        installApk(path)
    }

    /** The installer did not finish (set by the activity with Android's reason). */
    fun installFailed(reason: String) {
        update = UpdateState.Failed(reason)
        note = reason
    }

    // ------------------------------------------------------------ background (Android audit, D177)

    /** The viewer that was open when the app went to the background. */
    private var reopen: Screen.Viewer? = null

    /** The app goes to the background: give back control and stop the stream. */
    fun stopped() {
        val v = screen as? Screen.Viewer ?: return
        if (stream.control) engine.control(false)
        engine.close()
        giveSpeakerBack()
        if (stream.recording != null) keepRecordings()
        reopen = v
    }

    /** The app comes back: the stream that was open starts again. */
    fun started() {
        // A recording that Android cut off when it ended the app.
        keepRecordings()
        val v = reopen ?: return
        reopen = null
        if (screen != v) return
        soundOf(v.address)
        shareOf(v.address)
        val err = engine.open(v.address)
        if (err.isNotEmpty()) {
            note = why(v.address, err)
            screen = Screen.Boxes
            engine.watch(true)
            return
        }
        stream = StreamInfo()
    }

    /** A code from another app (a link or a share): the sheet asks to check it first. */
    fun code(text: String, fromOtherApp: Boolean) {
        // The pairing with this code runs already.
        if ((sheet as? Sheet.Pair)?.let { it.busy && it.text == text } == true) return
        Json.pairLink(engine.pairLink(text)).fold(
            onSuccess = { sheet = Sheet.Pair(text, it, fromOtherApp = fromOtherApp) },
            onFailure = { note = it.message },
        )
    }

    fun code(text: String) = code(text, fromOtherApp = false)

    /** The name the box lists this phone under. */
    val deviceName: String by lazy { engine.deviceName() }

    fun pair() {
        val p = sheet as? Sheet.Pair ?: return
        if (p.busy) return
        val number = engine.newPairing()
        val now = p.copy(busy = true, error = null, number = number)
        sheet = now
        runner.run({ Json.paired(engine.pair(p.text, deviceName, number)) }) { r ->
            val late = r.exceptionOrNull() as? Stopped
            if (late != null) {
                note = "The pairing with ${late.box} was stopped. This phone can be on the list of devices of the box."
                return@run
            }
            // The number, not the code: the same code can be used again while this one still ran.
            if ((sheet as? Sheet.Pair)?.number != number) return@run
            r.fold(
                onSuccess = {
                    sheet = null
                    note = "Paired with $it."
                    poll()
                },
                onFailure = { sheet = now.copy(busy = false, error = why(p.link.host, it.message ?: "Pairing failed.")) },
            )
        }
    }

    // ------------------------------------------------------------ editing

    fun edit(b: SavedBox) {
        sheet = Sheet.Edit(b.address, b.name, b.tunnel)
    }

    fun saveEdit(name: String, tunnel: String) {
        val e = sheet as? Sheet.Edit ?: return
        if (name.isBlank()) {
            sheet = e.copy(error = "Give the box a name.")
            return
        }
        val err = engine.edit(e.address, name.trim(), tunnel.trim())
        if (err.isNotEmpty()) {
            sheet = e.copy(error = err)
            return
        }
        sheet = null
        note = "Saved ${name.trim()}."
        poll()
    }

    fun askRemove() {
        val e = sheet as? Sheet.Edit ?: return
        sheet = Sheet.Remove(e.address, e.name)
    }

    fun askRemove(b: SavedBox) {
        sheet = Sheet.Remove(b.address, b.name)
    }

    fun remove() {
        val r = sheet as? Sheet.Remove ?: return
        engine.remove(r.address)
        prefs.put(soundKey(r.address), "")
        prefs.put(fitKey(r.address), "")
        prefs.put(shareKey(r.address), "")
        if (defaultBox?.address == r.address) chooseDefault(null)
        sheet = null
        note = "Removed ${r.name}."
        poll()
    }

    // ------------------------------------------------------------ the viewer

    fun open(b: SavedBox) {
        if (!b.signedIn) {
            sheet = Sheet.SignIn(b.address, b.name)
            return
        }
        soundOf(b.address)
        shareOf(b.address)
        fit = named(prefs.get(fitKey(b.address), prefs.get("fit", "")), Fit.Stretch)
        val err = engine.open(b.address)
        if (err.isNotEmpty()) {
            note = why(b.address, err)
            return
        }
        engine.watch(false)
        stream = StreamInfo()
        sticky = emptySet()
        looks = 0
        screen = Screen.Viewer(b.address, b.name)
    }

    fun toggleControl() {
        engine.control(!stream.control)
        sheet = null
    }

    /** A tap while watching. In control, the fingers are the mouse ([mouse]). */
    fun tap(x: Float, y: Float) {
        if (stream.control) return mouse.click(x, y, LEFT)
        if (fullScreen) {
            // While watching in full screen, a tap shows or hides the controls.
            dock = !dock
            touchDock()
            return
        }
        note = "Take control first."
    }

    /** What the fingers do on the source while this phone controls it (D229). */
    val mouse = object : MouseOut {
        private var restX = 0f
        private var restY = 0f

        override fun click(x: Float, y: Float, button: Int) {
            if (!stream.control) return
            // In full screen, a click also brings the controls back.
            if (fullScreen) {
                dock = true
                touchDock()
            }
            for (b in listOf(button, 0)) if (stream.relative) engine.moved(0, 0, b, 0) else engine.pointer(x, y, b, 0)
        }

        override fun drag(x: Float, y: Float, held: Boolean) {
            if (stream.control) engine.pointer(x, y, if (held) LEFT else 0, 0)
        }

        override fun moveBy(dx: Float, dy: Float, held: Boolean) {
            if (!stream.control) return
            // Whole pixels go out, and the rest waits: a slow finger moves the pointer too.
            restX += dx * stream.width
            restY += dy * stream.height
            val (px, py) = restX.toInt() to restY.toInt()
            restX -= px
            restY -= py
            engine.moved(px, py, if (held) LEFT else 0, 0)
        }

        override fun wheel(x: Float, y: Float, steps: Int) {
            if (!stream.control) return
            if (stream.relative) engine.moved(0, 0, 0, steps) else engine.pointer(x, y, 0, steps)
        }
    }

    /**
     * The relative mouse type captures a real mouse (D236). Off: the pointer stays free, and the one
     * of the source goes to its place. A remote desktop such as VNC needs this (D255).
     */
    var captureMouse: Boolean by mutableStateOf(prefs.get(CAPTURE_MOUSE, "") != "no")
        private set

    /** A real mouse sends movements, and not places. */
    val stepsOfMouse: Boolean get() = stream.relative && captureMouse

    fun chooseCapture(on: Boolean) {
        captureMouse = on
        prefs.put(CAPTURE_MOUSE, if (on) "" else "no")
    }

    /** What a real mouse does on the source while this device controls it (D233). */
    val realMouse = object : RealMouseOut {
        private var restX = 0f
        private var restY = 0f

        override fun at(x: Float, y: Float, buttons: Int) {
            if (stream.control) engine.pointer(x, y, buttons, 0)
        }

        override fun by(dx: Float, dy: Float, buttons: Int) {
            if (!stream.control) return
            // Whole pixels go out, and the rest waits: a slow mouse moves the pointer too.
            restX += dx * stream.width
            restY += dy * stream.height
            val (px, py) = Math.round(restX) to Math.round(restY)
            restX -= px
            restY -= py
            engine.moved(px, py, buttons, 0)
        }

        override fun turn(x: Float, y: Float, buttons: Int, steps: Int) {
            if (!stream.control) return
            if (stepsOfMouse) engine.moved(0, 0, buttons, steps) else engine.pointer(x, y, buttons, steps)
        }
    }

    /** A real mouse clicks on the source only. In full screen, the lower edge shows the controls. */
    fun edge() {
        if (!fullScreen) return
        dock = true
        touchDock()
    }

    /** The keys of a real keyboard that are down. */
    private val down = linkedSetOf<String>()

    /**
     * A key of a real keyboard in the viewer (D233). True: the key is for the source, and Android
     * does nothing with it. Ctrl+Alt+C takes control and Ctrl+Alt+R gives it back, as in the
     * desktop client. With the relative mouse type, Ctrl+Alt+M frees the mouse or captures it.
     */
    fun hardKey(code: String, pressed: Boolean): Boolean {
        if (screen !is Screen.Viewer || sheet != null) return false
        if (typing) {
            // Esc closes nothing here: it goes to the source.
            if (code != "Escape" || !stream.control) return false
            if (pressed) key(code)
            return true
        }
        val again = code in down
        if (pressed) down += code else down -= code
        val ctrlAlt = down.any { it.startsWith("Control") } && down.any { it.startsWith("Alt") }
        if (!stream.control) {
            if (!pressed || !ctrlAlt || code != "KeyC" || !stream.keyboard) return false
            if (!again) engine.control(true)
            return true
        }
        if (pressed && ctrlAlt && code == "KeyR") {
            keyboardLost()
            engine.control(false)
            released = code
            return true
        }
        if (pressed && ctrlAlt && code == "KeyM" && stream.relative) {
            keyboardLost()
            chooseCapture(!captureMouse)
            say(if (captureMouse) "Click the picture to capture the mouse." else "The mouse is free. Ctrl+Alt+M captures it again.")
            released = code
            return true
        }
        if (!pressed && released == code) {
            released = null
            return true
        }
        // The source repeats a key that stays down.
        if (!pressed || !again) engine.hold(code, pressed)
        return true
    }

    /** The key of a shortcut of the app: its release is not for the source. */
    private var released: String? = null

    /** Another window has the keyboard now, or the app closes: no key stays down on the source. */
    fun keyboardLost() {
        if (down.isEmpty()) return
        down.clear()
        if (stream.control) engine.keysUp()
    }

    fun toggleSticky(code: String) {
        sticky = if (code in sticky) sticky - code else sticky + code
    }

    fun key(code: String) {
        if (!stream.control) {
            note = "Take control first."
            return
        }
        engine.key(code, sticky.toList())
        sticky = emptySet()
    }

    /** *Send* beside the typing field: the whole text goes to the source. False: it did not go, and the field keeps it. */
    fun sendTyped(text: String): Boolean {
        if (!stream.control) {
            note = "Take control first."
            return false
        }
        // *Send* on the phone's keyboard in an empty field is Enter, as in a console.
        if (text.isEmpty()) key("Enter") else engine.typed(text, sticky.toList())
        sticky = emptySet()
        return true
    }

    /** The typing field is open: a real keyboard types into it, and *Send* sends the text. */
    var typing = false

    fun specialKeys(): List<String> = Json.strings(engine.specialKeys())

    fun sendSpecial(i: Int) {
        sheet = null
        if (!stream.control) {
            note = "Take control first."
            return
        }
        if (specialKeys().getOrNull(i) == "Ctrl+Alt+Del") {
            sheet = Sheet.Ask("Send Ctrl+Alt+Del?", "On a PC at the firmware screen or a Linux console this restarts it at once.", "Send") { engine.sendSpecial(i) }
        } else {
            engine.sendSpecial(i)
        }
    }

    /** *Yes* to the question of [Sheet.Ask]. */
    fun confirmed() {
        val a = sheet as? Sheet.Ask ?: return
        sheet = null
        a.then()
    }

    fun playMacro(name: String) {
        sheet = null
        if (stream.control) engine.playMacro(name) else note = "Take control first."
    }

    fun rehome() {
        sheet = null
        engine.rehome()
    }

    fun wake() {
        sheet = null
        engine.power("wake")
    }

    fun askPowerButton() {
        sheet = Sheet.Ask(
            "Press the power button?",
            "The box presses the source's power button briefly: a running computer usually shuts down or sleeps, one that is off starts.",
            "Press it",
        ) { engine.power("press") }
    }

    /** Null: *Automatic*. */
    fun chooseQuality(level: Int?) {
        sheet = null
        engine.tune("", level?.toString() ?: "auto")
    }

    fun askMouseType(relative: Boolean) {
        if (relative == stream.relative) return closeSheet()
        sheet = if (relative) {
            Sheet.Ask(
                "Present a relative mouse?",
                "For sources that ignore an absolute pointer (DVRs, some phones, consoles and firmware screens). The source sees the keyboard and mouse unplugged and plugged in again, and you take control again. The picture is then a touchpad. It changes the box for everyone.",
                "Change",
            ) { engine.tune("relative", "") }
        } else {
            Sheet.Ask(
                "Present an absolute mouse?",
                "The pointer lands exactly where you point. The source sees the keyboard and mouse unplugged and plugged in again, and you take control again. It changes the box for everyone.",
                "Change",
            ) { engine.tune("absolute", "") }
        }
    }

    fun details(): List<Pair<String, String>> = Json.details(engine.details())

    /** Close the stream and open it again. A recording ends and is kept. */
    fun reconnect() {
        val v = screen as? Screen.Viewer ?: return
        sheet = null
        val recorded = stream.recording != null
        val err = engine.open(v.address)
        if (recorded) keepRecordings()
        stream = StreamInfo()
        sticky = emptySet()
        if (err.isNotEmpty()) note = why(v.address, err)
        poll()
    }

    fun sendText(t: String) {
        sheet = null
        if (t.isEmpty()) return
        if (!stream.control) {
            note = "Take control first."
            return
        }
        engine.text(t)
    }

    /** *Postpone* on the card of a restart. */
    fun postponeRestart() {
        engine.postponeRestart()
        poll()
    }

    fun newPicture() {
        engine.keyframe()
        sheet = null
    }

    fun chooseFit(f: Fit) {
        fit = f
        // Each box keeps its own, as in the desktop client.
        prefs.put((screen as? Screen.Viewer)?.let { fitKey(it.address) } ?: "fit", f.name)
        sheet = null
    }

    fun toggleStatistics() {
        statistics = !statistics
    }

    /** Full screen: the floating bar with the controls (D177). It hides after a few seconds. */
    /** Counts the touches in full screen: the dock's timer starts again with each one. */
    var dockTouches: Int by mutableStateOf(0)
        private set

    fun touchDock() {
        dockTouches++
    }

    var dock: Boolean by mutableStateOf(false)
        private set

    /** A double tap on the picture: full screen on or off. */
    fun doubleTap() = toggleFullScreen()

    /** No touch on the dock for a few seconds: it hides, but not while a sheet is open. */
    fun hideDock() {
        if (sheet == null) dock = false
    }

    fun toggleFullScreen() {
        fullScreen = !fullScreen
        dock = fullScreen
        sheet = null
    }

    // ------------------------------------------------------------ the admin page (D185)

    /** What each signed-in box says about its admin page. A box that is missing is being asked. */
    var pages: Map<String, Result<PageStatus>> by mutableStateOf(emptyMap())
        private set

    /** The box that is asked to open its page or to change the switch. */
    var pageBusy: String? by mutableStateOf(null)
        private set

    /** The options of a box's admin page. The box is asked now, and not again while they show. */
    fun pageOptions(b: SavedBox) {
        sheet = Sheet.Page(b.address, b.name)
        pages = pages - b.address
        loadPage(b.address)
    }

    /** The box of the open options has a new address (D192), or is gone. A running question ends first. */
    private fun followBox(s: Sheet.Page) {
        if (pageBusy == s.address || boxes.any { it.address == s.address }) return
        val b = boxes.singleOrNull { it.name == s.name && it.signedIn }
        if (b == null) sheet = null else pageOptions(b)
    }

    /** The last question about each box: only its answer counts. */
    private val pageAsked = mutableMapOf<String, Any>()

    private fun loadPage(address: String) {
        val question = Any()
        pageAsked[address] = question
        runner.run({ runCatching { Json.pageStatus(engine.adminPage(address)).getOrThrow() } }) {
            if (pageAsked[address] === question) pages = pages + (address to it)
        }
    }

    fun openPage(b: SavedBox) {
        if (webView() < WEB_VIEW_MIN) tell(b.address, b.name, OLD_WEB_VIEW) else askPage(b.address, b.name, PageAsk.Open, "", "")
    }

    /** An error about the admin page: in the open options of that box, which cover a note. */
    private fun tell(address: String, name: String, err: String) {
        val s = sheet
        if (s is Sheet.Page && s.address == address) sheet = s.copy(error = err) else note = if (s == null) err else "$name: $err"
    }

    /** The switch: the admin page over the internet. The box asks for the code or the password. */
    fun setPageRemote(b: SavedBox, on: Boolean) = askPage(b.address, b.name, if (on) PageAsk.TurnOn else PageAsk.TurnOff, "", "")

    fun confirmPage(answer: String) {
        val s = sheet as? Sheet.PageConfirm ?: return
        if (answer.isBlank() || pageBusy != null) return
        sheet = s.copy(busy = true, error = null)
        askPage(s.address, s.name, s.ask, if (s.code) "code" else "password", answer)
    }

    private fun askPage(address: String, name: String, ask: PageAsk, kind: String, answer: String) {
        if (pageBusy != null) return
        pageBusy = address
        val from = screen
        val confirming = kind.isNotEmpty()
        val options = (sheet as? Sheet.Page)?.copy(error = null)
        if (options != null) sheet = options
        runner.run({
            runCatching {
                Json.page(if (ask == PageAsk.Open) engine.adminPageOpen(address, kind, answer) else engine.adminPageRemote(address, ask == PageAsk.TurnOn, kind, answer)).getOrThrow()
            }
        }) { r ->
            pageBusy = null
            val s = sheet as? Sheet.PageConfirm
            // The person went on to something else, or closed the sheet: nothing opens now.
            val waits = screen == from && if (confirming) s?.address == address && s.ask == ask else sheet == options
            r.fold(
                onFailure = {
                    val err = why(address, it.message ?: "The box did not answer.")
                    if (waits && s != null) sheet = s.copy(busy = false, error = err) else tell(address, name, err)
                },
                onSuccess = { a ->
                    when (a) {
                        is PageReply.Link -> if (waits) {
                            sheet = null
                            engine.watch(false)
                            screen = Screen.AdminPage(address, name, a.url, from)
                        } else {
                            engine.adminPageClose()
                        }
                        is PageReply.Remote -> {
                            if (waits) sheet = s?.from ?: options
                            note = "The admin page over the internet is ${if (a.on) "on" else "off"}."
                            // The switch as the box says it is now. An older answer does not change it back.
                            pages[address]?.getOrNull()?.let {
                                pageAsked.remove(address)
                                pages = pages + (address to Result.success(it.copy(remote = a.on)))
                            }
                        }
                        is PageReply.Confirm -> if (waits) sheet = Sheet.PageConfirm(address, name, ask, a.code, error = a.why, from = s?.from ?: options)
                    }
                },
            )
        }
    }

    fun closePage() {
        val p = screen as? Screen.AdminPage ?: return
        engine.adminPageClose()
        screen = p.from
        engine.watch(p.from == Screen.Boxes)
    }

    fun say(text: String) {
        note = text
    }

    // ------------------------------------------------------------ the rest

    fun settings() {
        screen = Screen.Settings
        engine.watch(false)
    }

    /** A page of the settings: About or Diagnostics. */
    fun show(page: Screen) {
        screen = page
    }

    fun chooseTheme(t: Theme) {
        theme = t
        prefs.put("theme", t.name)
    }

    /** In Settings, and in *More* while a stream is open: it counts at once. */
    fun chooseDecoding(d: Decoding) {
        decoding = d
        prefs.put("decoding", d.name)
        engine.videoDecoding(d.name)
        sheet = null
    }

    /** The phone, for a fault report: its Android version and maker (set by the activity). */
    var phone: String = ""

    /** Which network the app uses (set by the activity's network watch). */
    var network: String = ""

    fun diagnostics(): String {
        val local = when (localNetwork) {
            LocalNetwork.Allowed -> "allowed or not needed"
            LocalNetwork.Off -> "off"
        }
        return listOf(engine.diagnostics(), phone, "Nearby devices (local network): $local", network).filter { it.isNotEmpty() }.joinToString("\n")
    }

    fun open(s: Sheet) {
        keyboardLost()
        sheet = s
    }

    /** A task on the background thread failed: the sheet that waits for it shows why. */
    fun failed(reason: String) {
        sheet = when (val s = sheet) {
            is Sheet.SignIn -> s.copy(busy = false, error = reason)
            is Sheet.Pair -> s.copy(busy = false, error = reason)
            is Sheet.PageConfirm -> s.copy(busy = false, error = reason)
            is Sheet.Page -> s.copy(error = reason)
            is Sheet.Trust -> if (s.contact == null) s.copy(contact = Result.failure(IllegalStateException(reason))) else s
            else -> {
                note = reason
                s
            }
        }
    }

    fun closeSheet() {
        sheet = (sheet as? Sheet.PageConfirm)?.from
    }

    fun noteSeen() {
        note = null
    }

    /** Back: true when the app used it, false to leave the app. */
    fun back(): Boolean {
        when {
            sheet != null -> closeSheet()
            fullScreen -> {
                fullScreen = false
                dock = false
            }
            screen is Screen.Viewer -> {
                engine.close()
                giveSpeakerBack()
                if (stream.recording != null) keepRecordings()
                screen = Screen.Boxes
                engine.watch(true)
                poll()
            }
            screen is Screen.AdminPage -> closePage()
            screen == Screen.Settings -> {
                screen = Screen.Boxes
                engine.watch(true)
            }
            screen == Screen.Permissions(first = true) -> permissionsSeen()
            screen == Screen.About || screen == Screen.Diagnostics || screen is Screen.Permissions -> screen = Screen.Settings
            else -> return false
        }
        return true
    }

    private fun addressKey(address: String): String {
        val a = address.trim().lowercase()
        return if (a.substringAfterLast(']').contains(':')) a else "$a:443"
    }
}
