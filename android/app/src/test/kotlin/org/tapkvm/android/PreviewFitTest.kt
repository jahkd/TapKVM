package org.tapkvm.android

import org.junit.Assert.assertEquals
import org.junit.Test

/** The scanner's camera picture: upright, not stretched, and filling its place. */
class PreviewFitTest {
    private fun check(viewW: Int, viewH: Int, bufW: Int, bufH: Int, sensor: Int, display: Int, wantAspect: Float, wantTurn: Float) {
        val f = previewFit(viewW, viewH, bufW, bufH, sensor, display)
        val (w, h) = f.shown()
        assertEquals("aspect ratio kept", wantAspect, w / h, 0.001f)
        assertEquals("turned upright", wantTurn, f.rotate, 0.001f)
        assertEquals("fills the place on one side", true, (w - viewW) < 0.5f || (h - viewH) < 0.5f)
        assertEquals("covers the width", true, w >= viewW - 0.5f)
        assertEquals("covers the height", true, h >= viewH - 0.5f)
    }

    @Test
    fun aPhoneHeldUpright() {
        // A back camera turned 90°, a 16:9 frame, a 4:3 place: the picture is 9:16, cropped.
        check(1000, 750, 1280, 720, sensor = 90, display = 0, wantAspect = 720f / 1280f, wantTurn = 0f)
        check(1000, 750, 1280, 960, sensor = 90, display = 0, wantAspect = 960f / 1280f, wantTurn = 0f)
    }

    @Test
    fun aPhoneTurnedOnItsSide() {
        check(1600, 1200, 1280, 960, sensor = 90, display = 90, wantAspect = 1280f / 960f, wantTurn = -90f)
        check(1600, 1200, 1280, 960, sensor = 90, display = 270, wantAspect = 1280f / 960f, wantTurn = 90f)
        check(1000, 750, 1280, 720, sensor = 90, display = 180, wantAspect = 720f / 1280f, wantTurn = 180f)
    }

    @Test
    fun aFrontCameraAndATabletCamera() {
        check(1000, 750, 1280, 960, sensor = 270, display = 0, wantAspect = 960f / 1280f, wantTurn = 0f)
        check(1000, 750, 1280, 960, sensor = 0, display = 0, wantAspect = 1280f / 960f, wantTurn = 0f)
    }

    @Test
    fun theSizeKeepsTheWholeView() {
        val sizes = listOf(1920 to 1080, 1280 to 720, 1440 to 1080, 1280 to 960, 640 to 480, 4000 to 3000)
        assertEquals("4:3, the shape of the sensor, nearest 1280×960", 1280 to 960, pickSize(sizes))
        assertEquals("no 4:3 size: the nearest", 1280 to 720, pickSize(listOf(1920 to 1080, 1280 to 720, 640 to 360)))
        assertEquals("no size at all", 1280 to 720, pickSize(emptyList()))
    }
}
