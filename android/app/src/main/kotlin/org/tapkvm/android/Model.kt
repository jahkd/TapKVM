package org.tapkvm.android

import java.util.Locale
import org.json.JSONArray
import org.json.JSONObject

/** How a saved box answers. */
enum class Status(val label: String) {
    Online("Online"),
    Offline("Offline"),
    /** Its tunnel leads to a box with another certificate. The box itself can be on. */
    OtherBox("Its tunnel leads to another box"),
    Unknown("Checking"),
}

/** A saved box. Its address shows on the list; its internet address never shows. */
data class SavedBox(val name: String, val address: String, val signedIn: Boolean, val tunnel: Boolean, val status: Status, val id: String = "")

/** A box on this network that is not saved. */
data class Found(val name: String, val address: String)

/** What a box shows at first contact. */
data class Contact(val name: String, val protocol: Int, val fingerprint: String, val reported: String) {
    /** The box reports another certificate than the one that answered: something is between them. */
    val differs: Boolean get() = reported.isNotEmpty() && normal(reported) != normal(fingerprint)
}

/** A pairing link, read. */
data class PairLink(val host: String, val code: String, val fingerprint: String)

/** A pairing that ended after the person went away from it. [box]: the name of the box. */
class Stopped(val box: String) : Exception()

/** What a box says about its admin page (D185). */
data class PageStatus(val remote: Boolean, val tunnel: Boolean, val canOpen: Boolean, val canChange: Boolean)

/** The box's answer when the app opens the admin page or changes the switch. */
sealed interface PageReply {
    data class Link(val url: String) : PageReply {
        // The link is a secret while it works: it stays out of every text.
        override fun toString() = "Link"
    }
    data class Remote(val on: Boolean) : PageReply

    /** The box wants the authenticator code, or the password; [why]: the last answer was wrong. */
    data class Confirm(val code: Boolean, val why: String?) : PageReply
}

/** The stream as the engine sees it. */
data class StreamInfo(
    val state: String = "Connecting…",
    val route: String = "",
    val control: Boolean = false,
    val keyboard: Boolean = false,
    val width: Int = 0,
    val height: Int = 0,
    val fps: Float = 0f,
    val details: String = "",
    /** The video decoder in use, with the reason when the hardware failed. */
    val decoder: String = "",
    val ended: String? = null,
    /** Why control is not available, when the box says so. */
    val note: String = "",
    /** The box restarts soon, after system updates (D198). */
    val restart: Restart? = null,
    /** Another number: the decoder needs a new surface (D215). */
    val surface: Int = 0,
    /** A short message to show once. */
    val say: String = "",
    /** The box can send sound. */
    val sound: Boolean = true,
    /** The sound device of the phone is open for this stream. */
    val playing: Boolean = false,
    /** The seconds of the recording, while one runs (D227). */
    val recording: Int? = null,
    /** Who holds control, "" for nobody. */
    val controller: String = "",
    /** The box shows the source a mouse that moves by steps, as a plugged-in one (for DVRs). */
    val relative: Boolean = false,
    /** This account may change the mouse type, while it is in control. */
    val mayMouse: Boolean = false,
    val macros: List<String> = emptyList(),
    /** Null: the box says nothing about it (an older one). */
    val quality: Quality? = null,
    /** The video hardware shows the picture (D215). */
    val hardware: Boolean = false,
)

/** The picture that the box sends to everyone (D125): the [level] of [levels], chosen by the box when [auto]. */
data class Quality(val may: Boolean, val auto: Boolean, val level: Int, val levels: List<String>)

/** The recordings that wait for the gallery, and how the last one ended. */
data class Recorded(val files: List<String>, val sound: Boolean?, val error: String)

/** `0:07`, `12:34` or `1:02:03`. */
fun clock(seconds: Int): String {
    val s = "%02d".format(Locale.ROOT, seconds % 60)
    val m = seconds / 60
    return if (m < 60) "$m:$s" else "${m / 60}:${"%02d".format(Locale.ROOT, m % 60)}:$s"
}

/** The button on the card of a restart. [Asked]: the box has not answered yet. */
enum class Postpone { No, Offer, Asked }

/** The countdown to a restart of the box, in words, and why. */
data class Restart(val text: String, val reason: String, val postpone: Postpone)

/** Whether the phone's screen stays on: while a stream is open, not after its end. */
fun keepScreenOn(s: StreamInfo): Boolean = s.ended == null

/** The text over the picture: the statistics, or the state while no live picture shows. */
fun textOverPicture(s: StreamInfo, statistics: Boolean): String? = when {
    statistics -> s.details
    // The panel in the middle says why it stopped.
    s.ended != null -> null
    s.width == 0 || s.state != "Connected" -> s.state
    else -> null
}

/** The menu item of a box that opens the sign-in. */
fun signInLabel(b: SavedBox): String = if (b.signedIn) "Sign in again" else "Sign in"

/** Reads the engine's JSON. A result with "error" becomes a failure with that text. */
object Json {
    fun boxes(s: String): List<SavedBox> = list(s) {
        SavedBox(
            it.getString("name"),
            it.getString("address"),
            it.optBoolean("signedIn"),
            it.optBoolean("tunnel"),
            when (it.optString("status")) {
                "online" -> Status.Online
                "offline" -> Status.Offline
                "other" -> Status.OtherBox
                else -> Status.Unknown
            },
            it.optString("id"),
        )
    }

    fun found(s: String): List<Found> = list(s) { Found(it.getString("name"), it.getString("address")) }

    fun contact(s: String): Result<Contact> = obj(s) {
        Contact(it.getString("name"), it.optInt("protocol"), it.getString("fingerprint"), it.optString("reported"))
    }

    fun pairLink(s: String): Result<PairLink> = obj(s) {
        PairLink(it.getString("host"), it.getString("code"), it.getString("fingerprint"))
    }

    /** The name of the box. A pairing that came too late fails with [Stopped]. */
    fun paired(s: String): Result<String> {
        val o = JSONObject(s)
        return if (o.has("stopped")) Result.failure(Stopped(o.getString("stopped"))) else obj(s) { it.getString("name") }
    }

    /** The update found: its version, "" when the app is current, or the error. */
    fun updateFound(s: String): Result<String> = obj(s) { it.optString("version", "") }

    /** The update downloaded and checked: the APK's path, or the error. */
    fun updatePath(s: String): Result<String> = obj(s) { it.getString("path") }

    fun pageStatus(s: String): Result<PageStatus> = obj(s) {
        PageStatus(it.optBoolean("remote"), it.optBoolean("tunnel"), it.optBoolean("canOpen"), it.optBoolean("canChange"))
    }

    fun page(s: String): Result<PageReply> = obj(s) {
        when {
            it.has("confirm") -> PageReply.Confirm(it.getString("confirm") == "code", if (it.has("why")) it.getString("why") else null)
            it.has("link") -> PageReply.Link(it.getString("link"))
            else -> PageReply.Remote(it.getBoolean("remote"))
        }
    }

    fun stream(s: String): StreamInfo {
        val o = JSONObject(s)
        return StreamInfo(
            state = o.text("state"),
            route = o.text("route"),
            control = o.optBoolean("control"),
            keyboard = o.optBoolean("keyboard"),
            width = o.optInt("width"),
            height = o.optInt("height"),
            fps = o.optDouble("fps", 0.0).toFloat(),
            details = o.text("details"),
            decoder = o.text("decoder"),
            ended = if (o.isNull("ended")) null else o.optString("ended"),
            note = o.text("note"),
            restart = o.optJSONObject("restart")?.let(::restart),
            surface = o.optInt("surface"),
            say = o.text("say"),
            sound = o.optBoolean("sound", true),
            playing = o.optBoolean("playing"),
            recording = if (o.isNull("recording")) null else o.optInt("recording"),
            controller = o.text("controller"),
            relative = o.optString("mouse") == "relative",
            mayMouse = o.optBoolean("mayMouse"),
            macros = o.optJSONArray("macros")?.let { strings(it.toString()) } ?: emptyList(),
            hardware = o.optBoolean("hardware"),
            quality = o.optJSONObject("quality")?.let { q ->
                Quality(q.optBoolean("may"), q.optBoolean("auto"), q.optInt("level"), strings(q.getJSONArray("levels").toString()))
            },
        )
    }

    private fun restart(o: JSONObject) = Restart(
        o.text("text"),
        o.text("reason"),
        when (o.optString("postpone")) {
            "offer" -> Postpone.Offer
            "asked" -> Postpone.Asked
            else -> Postpone.No
        },
    )

    /** A string value, empty when the engine left it out. Android's org.json reads null as "null". */
    private fun JSONObject.text(key: String): String = if (isNull(key)) "" else optString(key)

    fun recorded(s: String): Recorded {
        val o = JSONObject(s)
        return Recorded(strings(o.getJSONArray("files").toString()), if (o.isNull("sound")) null else o.optBoolean("sound"), o.text("error"))
    }

    fun details(s: String): List<Pair<String, String>> {
        val a = JSONArray(s)
        return (0 until a.length()).map { a.getJSONArray(it).let { r -> r.getString(0) to r.getString(1) } }
    }

    fun strings(s: String): List<String> {
        val a = JSONArray(s)
        return (0 until a.length()).map { a.getString(it) }
    }

    private fun <T> list(s: String, f: (JSONObject) -> T): List<T> {
        val a = JSONArray(s)
        return (0 until a.length()).map { f(a.getJSONObject(it)) }
    }

    private fun <T> obj(s: String, f: (JSONObject) -> T): Result<T> {
        val o = JSONObject(s)
        return if (o.has("error")) Result.failure(Failure(o.getString("error"))) else Result.success(f(o))
    }
}

/** A failure the engine reported, in words for people. */
class Failure(message: String) : Exception(message)

/** A fingerprint without separators, in lower case. */
fun normal(fp: String): String = fp.filter { it.isLetterOrDigit() }.lowercase()

/** A fingerprint in pairs: `AB:CD:…`. */
fun pretty(fp: String): String = normal(fp).uppercase().chunked(2).joinToString(":")
