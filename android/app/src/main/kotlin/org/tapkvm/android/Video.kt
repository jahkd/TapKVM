package org.tapkvm.android

import android.media.MediaCodecInfo
import android.media.MediaCodecInfo.CodecCapabilities.FEATURE_LowLatency
import android.media.MediaCodecList
import android.media.MediaFormat.MIMETYPE_VIDEO_AVC
import org.json.JSONArray
import org.json.JSONObject

/** How the picture is decoded (D215). */
enum class Decoding(val label: String) { Automatic("Automatic"), Hardware("Hardware"), Software("Software") }

/** The text below the three values. */
fun decodingHint(automaticUsesHardware: Boolean): String =
    (if (automaticUsesHardware) "Automatic uses the video hardware of the device if it works." else "Automatic uses software on Android.") +
        " Hardware uses less power. If it fails, the app continues in software. Select Software if the picture is wrong or late."

/** What decodes now: the choice of the person can be another one, when the hardware failed. */
fun inUse(s: StreamInfo): String? = s.decoder.ifEmpty { null }?.let { "In use now: $it" }

/** An H.264 decoder of this phone. [rate]: the frames a second for a width and a height, 0 for a size that it does not take. */
data class VideoDecoder(
    val name: String,
    val hardware: Boolean,
    val lowLatency: Boolean,
    val widths: IntRange,
    val heights: IntRange,
    val rate: (Int, Int) -> Int,
)

/** The sizes that a box can send, the largest first. */
private val SIZES = listOf(3840 to 2160, 2560 to 1440, 1920 to 1200, 1920 to 1080, 1280 to 720)

/** The hardware for the stream: those with low latency first, else in the order of Android. */
fun hardwareDecoders(all: List<VideoDecoder>): List<VideoDecoder> =
    // A secure decoder is for protected films only.
    all.filter { it.hardware && !it.name.endsWith(".secure") }.distinctBy { it.name }.sortedByDescending { it.lowLatency }

/** The first one, with the others for when it fails (D265), or "" without video hardware. */
fun hardware(all: List<VideoDecoder>, memory: Boolean = false): String {
    val found = hardwareDecoders(all).map { JSONObject(limits(it, memory)) }
    val first = found.firstOrNull() ?: return ""
    return first.put("others", JSONArray(found.drop(1))).toString()
}

/** The answers of those that have one. A maker's error in one decoder does not hide the others. */
fun <T, R : Any> eachThatAnswers(all: List<T>, ask: (T) -> R?): List<R> = all.mapNotNull { runCatching { ask(it) }.getOrNull() }

/** The size that the decoder takes for this picture: the same one, or the next one that 16 divides. */
fun sizeTaken(w: Int, h: Int, takes: (Int, Int) -> Boolean): Pair<Int, Int>? =
    listOf(w to h, (w + 15) / 16 * 16 to (h + 15) / 16 * 16).firstOrNull { takes(it.first, it.second) }

/** The frames a second to count on. What the maker measured counts, when it is there: the format alone allows more.
 *  A slow measurement does not rule 720p at 30 out, because the engine sees if the pictures come late. */
fun usableRate(w: Int, h: Int, format: Double, measured: Double?): Int {
    val rate = minOf(format, measured ?: format).toInt()
    return if (rate < 30 && format >= 30 && w * h <= 1280 * 720) 30 else rate
}

/** The limits for the engine. [memory]: its colours were wrong on the screen of this device (D244) (crates/tapkvm-mobile/src/decoder.rs), or "" without video hardware. */
fun limits(d: VideoDecoder?, memory: Boolean = false): String {
    if (d == null) return ""
    val modes = JSONArray()
    for ((w, h) in SIZES) {
        val fps = d.rate(w, h)
        if (fps > 0) modes.put(JSONObject().put("width", w).put("height", h).put("fps", fps))
    }
    return JSONObject()
        .put("name", d.name)
        .put("lowLatency", d.lowLatency)
        .put("memory", memory)
        .put("minWidth", d.widths.first)
        .put("minHeight", d.heights.first)
        .put("maxWidth", d.widths.last)
        .put("maxHeight", d.heights.last)
        .put("modes", modes)
        .toString()
}

/** The H.264 decoders that Android lists. The first question takes a moment: call it off the main thread. */
fun videoDecoders(): List<VideoDecoder> = MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos
    .filter { !it.isEncoder && !it.isAlias && it.supportedTypes.any { t -> t.equals(MIMETYPE_VIDEO_AVC, ignoreCase = true) } }
    .let { eachThatAnswers(it, ::videoDecoder) }

private fun videoDecoder(i: MediaCodecInfo): VideoDecoder? {
    val c = i.getCapabilitiesForType(MIMETYPE_VIDEO_AVC)
    val v = c.videoCapabilities ?: return null
    return VideoDecoder(
        i.name,
        // A maker can forget to say so. The engine goes on in software if it is none.
        i.isHardwareAccelerated || (i.isVendor && !i.isSoftwareOnly),
        c.isFeatureSupported(FEATURE_LowLatency),
        v.supportedWidths.lower..v.supportedWidths.upper,
        v.supportedHeights.lower..v.supportedHeights.upper,
    ) { w, h ->
        val (tw, th) = sizeTaken(w, h, v::isSizeSupported) ?: return@VideoDecoder 0
        usableRate(w, h, v.getSupportedFrameRatesFor(tw, th).upper, v.getAchievableFrameRatesFor(tw, th)?.upper)
    }
}

/**
 * Hands the surface of the newest view on. A new view can have its surface before the old one
 * says that its surface is gone, and that must not take the new one away.
 */
class CurrentSurface<T>(private val give: (T?) -> Unit) {
    private var owner: Any? = null

    fun here(from: Any, surface: T) {
        owner = from
        give(surface)
    }

    fun gone(from: Any) {
        if (owner !== from) return
        owner = null
        give(null)
    }
}
