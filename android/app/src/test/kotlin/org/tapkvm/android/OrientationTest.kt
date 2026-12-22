package org.tapkvm.android

import android.content.pm.ActivityInfo
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

class OrientationTest {
    private val viewer = Screen.Viewer("192.0.2.10", "Desk")

    @Test
    fun theViewerTurnsToLandscapeAlsoWhenRotationIsLocked() {
        // SENSOR_LANDSCAPE: landscape when the rotation lock is on, either side up by the sensor.
        // FULL_USER obeys the lock, so a phone locked upright stays upright.
        for (locked in listOf(true, false)) for (portrait in listOf(true, false)) {
            assertEquals(ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE, orientationFor(viewer, locked, portrait))
        }
    }

    @Test
    fun theOtherScreensFollowThePhone() {
        for (s in listOf(Screen.Boxes, Screen.Settings)) for (portrait in listOf(true, false)) {
            assertEquals(ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED, orientationFor(s, false, portrait))
        }
    }

    @Test
    fun withTheLockOnTheListGoesBackToItsSideAfterTheViewer() {
        // Android moves the locked rotation to landscape while the viewer shows; Back must not keep it.
        assertEquals(ActivityInfo.SCREEN_ORIENTATION_USER_PORTRAIT, orientationFor(Screen.Boxes, true, true))
        assertEquals(ActivityInfo.SCREEN_ORIENTATION_USER_PORTRAIT, orientationFor(Screen.Settings, true, true))
        assertEquals(ActivityInfo.SCREEN_ORIENTATION_USER_LANDSCAPE, orientationFor(Screen.Boxes, true, false))
    }

    @Test
    fun onlyOrientationForSetsTheOrientation() {
        // The egui app was landscape while watching (D157); the rewrite in Compose (D166) lost it
        // because the activity set the orientation itself. Every screen goes through orientationFor.
        val code = File("src/main/kotlin").walkTopDown().filter { it.isFile && it.extension == "kt" }
            .associate { it.name to it.readText() }
        val sets = code.flatMap { (name, text) -> Regex("""requestedOrientation\s*=\s*(.*)""").findAll(text).map { name to it.groupValues[1].trim() }.toList() }
        assertEquals(listOf("TapKvmActivity.kt" to "orientationFor(m.screen, locked, portraitBefore[0])"), sets)
        val constants = code.filter { (_, text) -> text.contains("SCREEN_ORIENTATION_") }.keys
        assertEquals(setOf("AppModel.kt"), constants)
        assertEquals(emptyList<String>(), code.filter { (_, text) -> text.contains("setRequestedOrientation") }.keys.toList())
        // A fixed orientation in the manifest would win over the code.
        assertFalse(File("src/main/AndroidManifest.xml").readText().contains("screenOrientation"))
    }
}
