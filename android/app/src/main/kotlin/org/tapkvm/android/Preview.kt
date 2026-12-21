package org.tapkvm.android

import kotlin.math.abs
import kotlin.math.max

/**
 * How the scanner draws the camera picture in its place (a TextureView).
 *
 * The camera gives the picture upright for the phone held in its natural way, and the
 * view first stretches it to fill the place. The transform undoes the stretch
 * ([sx], [sy]), turns the picture against the turn of the screen ([rotate], degrees),
 * then scales it evenly ([scale]) until it covers the place. All about the centre.
 */
data class PreviewFit(val viewW: Int, val viewH: Int, val sx: Float, val sy: Float, val rotate: Float, val scale: Float) {
    /** The size of the picture on the screen after the transform (it may be larger than the place). */
    fun shown(): Pair<Float, Float> {
        val w = viewW * sx
        val h = viewH * sy
        val (rw, rh) = if (abs(rotate) % 180f == 90f) h to w else w to h
        return rw * scale to rh * scale
    }
}

/**
 * [bufW]×[bufH]: the camera's output size. [sensor]: its turn from the natural
 * orientation (degrees). [display]: the turn of the screen (0, 90, 180, 270).
 */
fun previewFit(viewW: Int, viewH: Int, bufW: Int, bufH: Int, sensor: Int, display: Int): PreviewFit {
    val turned = sensor % 180 != 0
    val natW = (if (turned) bufH else bufW).toFloat()
    val natH = (if (turned) bufW else bufH).toFloat()
    val rotate = when ((display % 360 + 360) % 360) {
        90 -> -90f
        180 -> 180f
        270 -> 90f
        else -> 0f
    }
    val (w, h) = if (rotate == 90f || rotate == -90f) natH to natW else natW to natH
    val scale = max(viewW / w, viewH / h)
    return PreviewFit(viewW, viewH, natW / viewW, natH / viewH, rotate, scale)
}

/** The camera size to use: 4:3 (the whole sensor) nearest 1280×960, else the nearest to that. */
fun pickSize(sizes: List<Pair<Int, Int>>): Pair<Int, Int> {
    val usable = sizes.filter { it.first <= 1920 }
    val target = 1280L * 960L
    val near = { s: Pair<Int, Int> -> abs(s.first.toLong() * s.second - target) }
    return usable.filter { it.first * 3 == it.second * 4 }.minByOrNull(near)
        ?: usable.minByOrNull(near)
        ?: (1280 to 720)
}
