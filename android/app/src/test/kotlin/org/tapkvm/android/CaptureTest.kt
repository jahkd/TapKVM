package org.tapkvm.android

import java.io.IOException
import java.time.LocalDateTime
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Snapshots and recordings of the viewer (D227). */
class CaptureTest {
    private val e = FakeEngine()
    private val m = AppModel(e, AtOnce, MapPrefs())
    private val kept = mutableListOf<String>()

    init {
        e.boxes = """[{"name":"rack","address":"192.0.2.5:443","signedIn":true,"tunnel":false,"status":"online"}]"""
        m.now = { LocalDateTime.of(2026, 12, 31, 0, 9, 34, 446_000_000) }
        m.keepVideo = { kept += it }
        m.poll()
        m.open(m.boxes.single())
        m.poll()
    }

    private fun records(seconds: Int?, more: String = "") {
        e.stream = """{"state":"Connected","width":1280,"height":720,"recording":$seconds$more}"""
        m.poll()
    }

    private fun ended(sound: Boolean = true) {
        e.recorded = """{"files":["/data/done/a.mkv"],"sound":$sound,"error":null}"""
    }

    @Test
    fun aSnapshotHasTheSizeOfThePictureAndTheTimeOfThePhone() {
        val asked = mutableListOf<String>()
        var why: String? = null
        m.keepPicture = { w, h, name, done -> asked += "$w $h $name"; done(why) }
        m.snapshot()
        assertEquals(listOf("1280 720 tapkvm-2026-12-31_00-09-34-446"), asked)
        assertEquals("Snapshot saved in Pictures/TapKVM.", m.note)
        why = "No space left on device"
        m.snapshot()
        assertEquals("The snapshot is not saved: No space left on device", m.note)
        e.stream = """{"state":"Connecting…"}"""
        m.poll()
        m.snapshot()
        assertEquals("No picture to save yet.", m.note)
        assertEquals(2, asked.size)
    }

    @Test
    fun aRecordingGoesToTheGalleryWhenItStops() {
        m.open(Sheet.More)
        m.toggleRecording()
        assertEquals("record tapkvm-2026-12-31_00-09-34-446", e.calls.last())
        assertNull(m.sheet)
        records(3)
        assertEquals(3, m.stream.recording)
        ended()
        m.toggleRecording()
        assertEquals("stopRecording", e.calls.last())
        assertEquals(listOf("/data/done/a.mkv"), kept)
        assertEquals("Recording saved in Movies/TapKVM.", m.note)
        assertNull(m.stream.recording)
        records(1)
        ended(sound = false)
        m.toggleRecording()
        assertEquals("Recording saved in Movies/TapKVM (no sound came).", m.note)
    }

    @Test
    fun aRecordingThatCannotStartSaysWhy() {
        e.record = "cannot record into x: full"
        m.toggleRecording()
        assertEquals("cannot record into x: full", m.note)
        assertTrue(kept.isEmpty())
    }

    @Test
    fun leavingTheBoxKeepsTheRecording() {
        records(9)
        ended()
        m.back()
        assertTrue("the stream ends first", e.calls.indexOf("close") in 0 until e.calls.lastIndexOf("stopRecording"))
        assertEquals(1, kept.size)
        // The same when the app goes to the background.
        m.open(m.boxes.single())
        records(9)
        ended()
        m.stopped()
        assertEquals(2, kept.size)
    }

    @Test
    fun aRecordingThatEndsByItselfIsKeptAndTheReasonStays() {
        records(9)
        ended()
        records(null, ""","say":"The recording stopped: No space left on device."""")
        assertEquals(1, kept.size)
        assertEquals("The recording stopped: No space left on device. Recording saved in Movies/TapKVM.", m.note)
        val calls = e.calls.count { it == "stopRecording" }
        records(null)
        assertEquals("once", calls, e.calls.count { it == "stopRecording" })
    }

    @Test
    fun aRecordingOfARunThatAndroidEndedIsKeptAtTheNextStart() {
        ended()
        e.recorded = e.recorded.replace("true", "null")
        val next = AppModel(e, AtOnce, MapPrefs())
        next.keepVideo = { kept += it }
        next.started()
        assertEquals(1, kept.size)
        assertEquals("Recording saved in Movies/TapKVM.", next.note)
        next.noteSeen()
        next.started()
        assertNull("nothing more to say", next.note)
    }

    @Test
    fun whatTheGalleryDoesNotTakeIsSaid() {
        m.keepVideo = { throw IOException("No space left on device") }
        records(9)
        ended()
        m.toggleRecording()
        assertEquals("The recording is not in the gallery yet: No space left on device. TapKVM tries again at its next start.", m.note)
        e.recorded = """{"files":[],"sound":null,"error":"No picture came from the box, so there is nothing to save."}"""
        records(1)
        m.toggleRecording()
        assertEquals("No picture came from the box, so there is nothing to save.", m.note)
    }

    @Test
    fun theTimeOfARecording() {
        assertEquals(listOf("0:07", "12:34", "1:02:03"), listOf(7, 754, 3723).map(::clock))
    }
}
