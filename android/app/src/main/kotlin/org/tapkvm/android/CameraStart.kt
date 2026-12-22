package org.tapkvm.android

import androidx.lifecycle.Lifecycle

/**
 * When the scanner's camera runs. It opens when the app is in front (never behind the question for
 * the permission) and closes in the background. Each [session] is a new view and a new camera thread.
 */
data class CameraRun(val session: Int, val shown: Boolean) {
    /** Android repeats the events up to now to a new observer: only a change counts. */
    fun on(e: Lifecycle.Event): CameraRun = when {
        e == Lifecycle.Event.ON_RESUME && !shown -> CameraRun(session + 1, true)
        e == Lifecycle.Event.ON_STOP -> copy(shown = false)
        else -> this
    }

    /** The button *Try again*. */
    fun again() = copy(session = session + 1)

    companion object {
        fun at(resumed: Boolean) = CameraRun(0, resumed)
    }
}

/** How long to wait before each new try to open a camera that failed. */
class CameraRetry {
    private var tries = 0
    private var pictures = 0

    /** Milliseconds, or null: no more tries. */
    fun next(): Long? {
        pictures = 0
        return WAITS.getOrNull(tries)?.also { tries++ }
    }

    /** A picture came. After [STEADY] of them the camera works, and later trouble gets all tries again. */
    fun picture() {
        if (++pictures >= STEADY) tries = 0
    }

    companion object {
        const val STEADY = 30
        private val WAITS = listOf(300L, 600L, 1000L, 1500L, 2500L)
    }
}

const val CAMERA_ASKED = "Allow the camera to scan the code, or choose a picture of it."
const val CAMERA_REFUSED =
    "Camera access is off for TapKVM. Allow it in Android's settings (Apps, TapKVM, Permissions), or choose a picture of the code."

/** The line under the camera's place: what a chosen picture gave counts first, with or without the camera. */
fun scannerLine(allowed: Boolean, problem: String?, picture: String?): String? =
    picture ?: if (allowed && problem == null) "Point the camera at the code." else null

/** The text over the camera's place, or null for the camera's own picture. */
fun cameraText(allowed: Boolean, refused: Boolean, problem: String?): String? = when {
    allowed -> problem
    refused -> CAMERA_REFUSED
    else -> CAMERA_ASKED
}
