package org.tapkvm.android

import androidx.lifecycle.Lifecycle.Event
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** When the scanner opens the camera, and what it shows until the camera runs (1.3.0). */
class CameraStartTest {
    /** Android repeats the events up to now to a new observer: the camera must not open a second time. */
    @Test
    fun theRepeatedEventsOpenTheCameraOnce() {
        var run = CameraRun.at(resumed = true)
        for (e in listOf(Event.ON_CREATE, Event.ON_START, Event.ON_RESUME)) run = run.on(e)
        assertEquals(CameraRun.at(resumed = true), run)
    }

    /** The question for the permission pauses the app: the camera opens when the app is back in front. */
    @Test
    fun theCameraWaitsUntilTheAppIsInFront() {
        val paused = CameraRun.at(resumed = false)
        assertTrue(!paused.shown && !paused.on(Event.ON_START).shown)
        assertTrue(paused.on(Event.ON_RESUME).shown)
    }

    @Test
    fun theBackgroundClosesTheCameraAndTheReturnOpensANewOne() {
        val first = CameraRun.at(resumed = true)
        assertEquals("a dialog over the app keeps it", first, first.on(Event.ON_PAUSE))
        val away = first.on(Event.ON_PAUSE).on(Event.ON_STOP)
        assertTrue(!away.shown)
        val back = away.on(Event.ON_START).on(Event.ON_RESUME)
        assertTrue(back.shown && back.session != first.session)
        assertTrue(back.again().session != back.session)
    }

    /** A camera that another program still closes, or that starts slowly, gets more than one try. */
    @Test
    fun aCameraThatFailsIsOpenedAgainForAFewSeconds() {
        val r = CameraRetry()
        val waits = generateSequence { r.next() }.toList()
        assertTrue("$waits", waits.size >= 4 && waits.sum() in 3_000..10_000 && waits == waits.sorted())
        assertNull(r.next())
        repeat(CameraRetry.STEADY - 1) { r.picture() }
        assertNull("a few pictures are not a camera that works", r.next())
        repeat(CameraRetry.STEADY) { r.picture() }
        assertNotNull("later trouble gets its own tries", r.next())
    }

    /** A picture without a code says so, also when the camera is refused: it is the only way left then. */
    @Test
    fun aPictureWithoutACodeSaysSo() {
        val none = "No pairing code in that picture."
        assertEquals(none, scannerLine(allowed = false, problem = null, picture = none))
        assertEquals(none, scannerLine(allowed = true, problem = null, picture = none))
        assertEquals("Point the camera at the code.", scannerLine(allowed = true, problem = null, picture = null))
        assertNull(scannerLine(allowed = true, problem = "Another app uses the camera.", picture = null))
        assertNull(scannerLine(allowed = false, problem = null, picture = null))
    }

    /** The refusal never shows while the camera is allowed. */
    @Test
    fun theTextFollowsThePermission() {
        assertEquals(CAMERA_ASKED, cameraText(allowed = false, refused = false, problem = null))
        assertEquals(CAMERA_REFUSED, cameraText(allowed = false, refused = true, problem = null))
        assertNull(cameraText(allowed = true, refused = true, problem = null))
        assertEquals("Another app uses the camera.", cameraText(allowed = true, refused = false, problem = "Another app uses the camera."))
    }
}
