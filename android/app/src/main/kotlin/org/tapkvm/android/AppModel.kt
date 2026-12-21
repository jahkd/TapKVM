package org.tapkvm.android

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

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

sealed interface Screen {
    data object Boxes : Screen
    data class Viewer(val address: String, val name: String) : Screen
    data object Settings : Screen
}

sealed interface Sheet {
    /** First contact: the certificate to accept. `contact` is null while the box is asked. */
    data class Trust(val address: String, val contact: Result<Contact>?) : Sheet
    data class SignIn(val address: String, val name: String, val busy: Boolean = false, val error: String? = null) : Sheet
    data class Pair(val text: String, val link: PairLink, val busy: Boolean = false, val error: String? = null) : Sheet
    data class Edit(val address: String, val name: String, val tunnel: Boolean, val error: String? = null) : Sheet
    data class Remove(val address: String, val name: String) : Sheet
    /** Add a box by its address. */
    data object Add : Sheet
    data object Scan : Sheet
    data object More : Sheet
    data object Keys : Sheet
    data object TypeText : Sheet
    data object PictureSize : Sheet
}

/** The name the box lists this phone under when it pairs. */
const val DEVICE_NAME = "Android (TapKVM)"

/**
 * The app's state and what each tap does. No Android views here: the screens
 * (Screens.kt) draw this, and the JVM tests drive it with a fake engine.
 */
class AppModel(private val engine: EngineApi, private val runner: Runner, private val prefs: Prefs) {
    var screen: Screen by mutableStateOf(Screen.Boxes)
        private set
    var sheet: Sheet? by mutableStateOf(null)
        private set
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
    var theme: Theme by mutableStateOf(Theme.valueOf(prefs.get("theme", Theme.Auto.name)))
        private set
    var fit: Fit by mutableStateOf(Fit.valueOf(prefs.get("fit", Fit.Whole.name)))
        private set
    var statistics: Boolean by mutableStateOf(false)
        private set
    var fullScreen: Boolean by mutableStateOf(false)
        private set

    /** Nearby devices (Android 17): without it the boxes on this network cannot be reached. */
    var localNetwork: LocalNetwork by mutableStateOf(LocalNetwork.Allowed)
        private set

    /** Shows Android's question, or its settings, for Nearby devices (set by the activity). */
    var askLocalNetwork: () -> Unit = {}

    /** Modifier keys held for the next key (Ctrl, Alt, Shift, Win). */
    var sticky: Set<String> by mutableStateOf(emptySet())
        private set

    /** Read the saved boxes and the boxes found again (each second while the list shows). */
    fun poll() {
        boxes = Json.boxes(engine.boxes())
        val saved = boxes.map { addressKey(it.address) }.toSet()
        nearby = Json.found(engine.nearby()).filter { addressKey(it.address) !in saved }
        if (screen is Screen.Viewer) {
            stream = Json.stream(engine.stream())
        }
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
            val shown = r.recoverCatching { throw IllegalStateException(why(a, it.message ?: "The box did not answer.")) }
            if ((sheet as? Sheet.Trust)?.address == a) sheet = Sheet.Trust(a, shown)
        }
    }

    fun accept() {
        val t = sheet as? Sheet.Trust ?: return
        val c = t.contact?.getOrNull() ?: return
        if (c.differs) return
        engine.trust(t.address, c.name, c.fingerprint)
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
        runner.run({ engine.signIn(s.address, user.trim(), password, code.trim()) }) { err ->
            if ((sheet as? Sheet.SignIn)?.address != s.address) return@run
            if (err.isEmpty()) {
                sheet = null
                note = "Signed in to ${s.name}."
                poll()
            } else {
                sheet = s.copy(busy = false, error = why(s.address, err))
            }
        }
    }

    // ------------------------------------------------------------ pairing

    fun scan() {
        sheet = Sheet.Scan
    }

    /** A code from the camera, a picture, a shared text or a tapped link. */
    fun code(text: String) {
        Json.pairLink(engine.pairLink(text)).fold(
            onSuccess = { sheet = Sheet.Pair(text, it) },
            onFailure = { note = it.message },
        )
    }

    fun pair() {
        val p = sheet as? Sheet.Pair ?: return
        if (p.busy) return
        sheet = p.copy(busy = true, error = null)
        runner.run({ Json.paired(engine.pair(p.text, DEVICE_NAME)) }) { r ->
            if ((sheet as? Sheet.Pair)?.text != p.text) return@run
            r.fold(
                onSuccess = {
                    sheet = null
                    note = "Paired with $it."
                    poll()
                },
                onFailure = { sheet = p.copy(busy = false, error = why(p.link.host, it.message ?: "Pairing failed.")) },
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
        val err = engine.open(b.address)
        if (err.isNotEmpty()) {
            note = why(b.address, err)
            return
        }
        engine.watch(false)
        stream = StreamInfo()
        sticky = emptySet()
        screen = Screen.Viewer(b.address, b.name)
    }

    fun toggleControl() {
        engine.control(!stream.control)
        sheet = null
    }

    fun tap(x: Float, y: Float) {
        if (!stream.control) {
            note = "Take control first."
            return
        }
        engine.pointer(x, y, 1, 0)
        engine.pointer(x, y, 0, 0)
    }

    fun drag(x: Float, y: Float, held: Boolean) {
        if (stream.control) engine.pointer(x, y, if (held) 1 else 0, 0)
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

    /** What the phone's keyboard added to the typing field since the last change. */
    fun typing(before: String, after: String) {
        if (!stream.control) return
        val same = before.commonPrefixWith(after).length
        repeat(before.length - same) { engine.key("Backspace", emptyList()) }
        val added = after.substring(same)
        if (added.isNotEmpty()) {
            engine.typed(added, sticky.toList())
            sticky = emptySet()
        }
    }

    /** Backspace in the empty typing field: the box gets one Backspace. */
    fun backspace() {
        if (stream.control) engine.key("Backspace", emptyList())
    }

    fun specialKeys(): List<String> = Json.strings(engine.specialKeys())

    fun sendSpecial(i: Int) {
        sheet = null
        if (!stream.control) {
            note = "Take control first."
            return
        }
        engine.sendSpecial(i)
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

    fun newPicture() {
        engine.keyframe()
        sheet = null
    }

    fun chooseFit(f: Fit) {
        fit = f
        prefs.put("fit", f.name)
        sheet = null
    }

    fun toggleStatistics() {
        statistics = !statistics
    }

    fun toggleFullScreen() {
        fullScreen = !fullScreen
        sheet = null
    }

    // ------------------------------------------------------------ the rest

    fun settings() {
        screen = Screen.Settings
        engine.watch(false)
    }

    fun chooseTheme(t: Theme) {
        theme = t
        prefs.put("theme", t.name)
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
        sheet = s
    }

    /** A task on the background thread failed: the sheet that waits for it shows why. */
    fun failed(reason: String) {
        sheet = when (val s = sheet) {
            is Sheet.SignIn -> s.copy(busy = false, error = reason)
            is Sheet.Pair -> s.copy(busy = false, error = reason)
            is Sheet.Trust -> if (s.contact == null) s.copy(contact = Result.failure(IllegalStateException(reason))) else s
            else -> {
                note = reason
                s
            }
        }
    }

    fun closeSheet() {
        sheet = null
    }

    fun noteSeen() {
        note = null
    }

    /** Back: true when the app used it, false to leave the app. */
    fun back(): Boolean {
        when {
            sheet != null -> sheet = null
            fullScreen -> fullScreen = false
            screen is Screen.Viewer -> {
                engine.close()
                screen = Screen.Boxes
                engine.watch(true)
                poll()
            }
            screen == Screen.Settings -> {
                screen = Screen.Boxes
                engine.watch(true)
            }
            else -> return false
        }
        return true
    }

    private fun addressKey(address: String): String {
        val a = address.trim().lowercase()
        return if (a.substringAfterLast(']').contains(':')) a else "$a:443"
    }
}
