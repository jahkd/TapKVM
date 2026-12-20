package org.tapkvm.android

import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Test

class PictureSizeTest {
    @Test
    fun fitKeepsThePictureWholeAndCropFillsThePlace() {
        // A 16:9 picture in a portrait place 400 × 800 dp.
        assertEquals(400.dp to 225.dp, pictureSize(Fit.Whole, 400.dp, 800.dp, 1280, 720, 2f))
        val (cw, ch) = pictureSize(Fit.Crop, 400.dp, 800.dp, 1280, 720, 2f)
        assertEquals(800.dp, ch)
        assertEquals(1422.2f, cw.value, 0.1f)
        assertEquals(400.dp to 800.dp, pictureSize(Fit.Stretch, 400.dp, 800.dp, 1280, 720, 2f))
        assertEquals(640.dp to 360.dp, pictureSize(Fit.Actual, 400.dp, 800.dp, 1280, 720, 2f))
    }

    @Test
    fun aWidePlaceFitsByHeight() {
        assertEquals(711.1f, pictureSize(Fit.Whole, 900.dp, 400.dp, 1280, 720, 2f).first.value, 0.1f)
    }

    @Test
    fun beforeThePictureComesItFillsThePlace() {
        assertEquals(300.dp to 200.dp, pictureSize(Fit.Whole, 300.dp, 200.dp, 0, 0, 2f))
    }
}
