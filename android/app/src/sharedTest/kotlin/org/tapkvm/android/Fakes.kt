package org.tapkvm.android

const val NOTHING_RECORDED = """{"files":[],"sound":null,"error":null}"""

/** The engine as the screens see it, with what each call did written down. */
class FakeEngine : EngineApi {
    val calls = mutableListOf<String>()
    var boxes = "[]"
    var nearby = "[]"
    var contact = """{"name":"rack","protocol":5,"fingerprint":"${"ab".repeat(32)}","reported":"${"ab".repeat(32)}"}"""
    var signIn = ""
    var open = ""
    var stream = """{"state":"Connected","route":"local","control":false,"keyboard":true,"width":1280,"height":720}"""
    var watching = false

    override fun boxes() = boxes
    override fun nearby() = nearby
    override fun watch(on: Boolean) { watching = on; calls += "watch $on" }
    override fun refresh() { calls += "refresh" }
    override fun contact(address: String) = contact.also { calls += "contact $address" }
    var trustRefused = ""
    override fun trust(address: String, name: String, fingerprint: String): String {
        calls += "trust $address $name"
        if (trustRefused.isEmpty()) boxes = """[{"name":"$name","address":"$address","signedIn":false,"tunnel":false,"status":"unknown"}]"""
        return trustRefused
    }
    override fun signIn(address: String, user: String, password: String, code: String) = signIn.also { calls += "signIn $address $user" }
    var pairCode = ""
    override fun pairCode(address: String, code: String) = pairCode.also { calls += "pairCode $address" }
    override fun hold(code: String, down: Boolean) { calls += "hold $code $down" }
    override fun keysUp() { calls += "keysUp" }
    override fun deviceName() = "Phone 8 (1a2b)"
    override fun pairLink(text: String) =
        if (text.startsWith("tapkvm://")) """{"host":"192.0.2.5:443","code":"123456","fingerprint":"${"cd".repeat(32)}"}""" else """{"error":"Not a pairing code."}"""
    private var pairing = 0
    override fun newPairing() = ++pairing
    /** The error of the next pairings. */
    var pairFails: String? = null
    override fun pair(text: String, device: String, number: Int): String {
        calls += "pair $device"
        pairFails?.let { return """{"error":"$it"}""" }
        return if (number == pairing) """{"name":"rack"}""" else """{"stopped":"rack"}"""
    }
    override fun edit(address: String, name: String, tunnel: String) = "".also { calls += "edit $address $name $tunnel" }
    override fun remove(address: String) { calls += "remove $address" }
    var look: (IntArray) -> String = { "" }
    override fun look(screen: IntArray) = look.invoke(screen)
    override fun videoHardware(limits: String) { calls += "videoHardware $limits" }
    override fun videoDecoding(choice: String) { calls += "videoDecoding $choice" }
    override fun shareDetails(on: Boolean) { calls += "shareDetails $on" }
    override fun sound(on: Boolean, volume: Int) { calls += if (on) "sound $volume" else "sound off" }
    override fun automaticUsesHardware() = false
    override fun open(address: String) = open.also { calls += "open $address" }
    override fun close() { calls += "close" }
    override fun stream() = stream
    var record = ""
    /** What the next [stopRecording] answers; then there is nothing more. */
    var recorded = NOTHING_RECORDED
    override fun record(name: String) = record.also { calls += "record $name" }
    override fun stopRecording() = recorded.also {
        calls += "stopRecording"
        recorded = NOTHING_RECORDED
    }
    override fun pointer(x: Float, y: Float, buttons: Int, wheel: Int) { calls += "pointer $x $y $buttons" + if (wheel == 0) "" else " wheel $wheel" }
    override fun moved(dx: Int, dy: Int, buttons: Int, wheel: Int) { calls += "moved $dx $dy $buttons $wheel" }
    override fun playMacro(name: String) { calls += "macro $name" }
    override fun rehome() { calls += "rehome" }
    override fun power(action: String) { calls += "power $action" }
    override fun tune(mouse: String, quality: String) { calls += "tune $mouse/$quality" }
    var details = """[["Server","rack"],["Address","192.0.2.5:443"],["Certificate","${"ab".repeat(32)}"],["Remote control","held by ann"]]"""
    override fun details() = details
    override fun control(take: Boolean) { calls += "control $take" }
    override fun specialKeys() = """["Ctrl+Alt+Del","Alt+Tab"]"""
    override fun sendSpecial(index: Int) { calls += "special $index" }
    override fun key(code: String, sticky: List<String>) { calls += "key $code $sticky" }
    override fun typed(text: String, sticky: List<String>) { calls += "typed $text $sticky" }
    override fun text(text: String) { calls += "text $text" }
    override fun keyframe() { calls += "keyframe" }
    override fun postponeRestart() { calls += "postponeRestart" }
    override fun diagnostics() = "TapKVM test"
    var page = """{"remote":false,"tunnel":true,"canOpen":true,"canChange":true}"""
    /** The answers to the next calls that open the page or change the switch. */
    val pageReplies = ArrayDeque<String>()
    override fun adminPage(address: String) = page.also { calls += "adminPage $address" }
    override fun adminPageRemote(address: String, on: Boolean, kind: String, answer: String): String {
        calls += "adminPageRemote $address $on $kind $answer".trim()
        return pageReplies.removeFirst()
    }
    override fun adminPageOpen(address: String, kind: String, answer: String): String {
        calls += "adminPageOpen $address $kind $answer".trim()
        return pageReplies.removeFirst()
    }
    override fun adminPageClose() { calls += "adminPageClose" }
    var updateFind = "{}"
    var updateDownload = """{"path":"/cache/updates/update.apk","version":"1.1.8"}"""
    /** The engine call itself fails (a JNI exception), as when the library panics. */
    var updateThrows = false
    override fun updateFind(): String {
        calls += "updateFind"
        if (updateThrows) throw IllegalStateException("panic")
        return updateFind
    }
    override fun updateDownload(dir: String) = updateDownload.also { calls += "updateDownload $dir" }
}

/** Keeps the work until [next], so that a test can act while the network is slow. A failure
 *  goes to [failed], as in the activity. */
class Later(private val failed: (String) -> Unit = {}) : Runner {
    private val waiting = ArrayDeque<() -> Unit>()
    override fun <T> run(work: () -> T, done: (T) -> Unit) {
        waiting += { runCatching(work).fold(done) { failed("Something went wrong: ${it.message}") } }
    }
    fun next() = waiting.removeFirst()()
}

/** Runs the work at once, as if the network answered straight away. */
object AtOnce : Runner {
    override fun <T> run(work: () -> T, done: (T) -> Unit) = done(work())
}

class MapPrefs : Prefs {
    val map = mutableMapOf<String, String>()
    override fun get(key: String, default: String) = map[key] ?: default
    override fun put(key: String, value: String) { map[key] = value }
}

