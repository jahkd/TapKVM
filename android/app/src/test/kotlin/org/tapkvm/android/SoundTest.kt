package org.tapkvm.android

import android.media.AudioManager
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The sound of the box on this phone (D226). */
class SoundTest {
    private val e = FakeEngine()
    private val prefs = MapPrefs()
    private val m = AppModel(e, AtOnce, prefs)
    private val phone = mutableListOf<String>()
    private var free = true

    init {
        m.takeSpeaker = { phone += "take"; free }
        m.leaveSpeaker = { phone += "leave" }
        e.boxes = """[{"name":"rack","address":"192.0.2.5:443","signedIn":true,"tunnel":false,"status":"online"},{"name":"den","address":"192.0.2.6:443","signedIn":true,"tunnel":false,"status":"online"}]"""
        m.poll()
        m.open(m.boxes[0])
    }

    private fun plays(on: Boolean = true) {
        e.stream = """{"state":"Connected","sound":true,"playing":$on}"""
        m.poll()
    }

    private fun told() = e.calls.last { it.startsWith("sound") }

    private val rack get() = m.boxes[0]
    private val den get() = m.boxes[1]

    @Test
    fun eachBoxKeepsItsOwnVolumeAndMute() {
        assertEquals("sound 100", told())
        assertTrue("the volume is there before the first sound", e.calls.indexOf("sound 100") < e.calls.indexOf("open 192.0.2.5:443"))
        m.changeVolume(30, false)
        assertEquals("sound 30", told())
        m.changeVolume(40, true)
        m.back()
        m.open(den)
        assertEquals("the other box has its own", "sound 100", told())
        m.toggleMute()
        assertEquals("sound off", told())
        m.back()
        m.open(rack)
        assertEquals("sound 40", told())
        // After a new start of the app.
        val next = FakeEngine().also { it.boxes = e.boxes }
        val again = AppModel(next, AtOnce, prefs)
        again.poll()
        again.open(again.boxes[1])
        assertTrue(again.muted)
        assertEquals("sound off", next.calls.last { it.startsWith("sound") })
        again.toggleMute()
        assertEquals("sound 100", next.calls.last { it.startsWith("sound") })
    }

    @Test
    fun aSliderThatStillMovesIsNotSaved() {
        m.changeVolume(10, false)
        m.back()
        m.open(rack)
        assertEquals(100, m.volume)
    }

    @Test
    fun aRemovedBoxLeavesNoVolume() {
        m.changeVolume(10, true)
        m.back()
        m.open(Sheet.Remove(rack.address, rack.name))
        m.remove()
        m.open(rack)
        assertEquals(100, m.volume)
    }

    @Test
    fun theSliderEndsTheMuteAndVolumeZeroIsNoSound() {
        m.toggleMute()
        m.changeVolume(20, true)
        assertFalse(m.muted)
        assertEquals("sound 20", told())
        m.changeVolume(0, true)
        assertEquals("sound off", told())
        m.toggleMute()
        m.toggleMute()
        assertEquals("Unmute must give sound", "sound 50", told())
        m.changeVolume(900, true)
        assertEquals(100, m.volume)
    }

    @Test
    fun aDamagedChoiceIsFullVolume() {
        prefs.put("sound 192.0.2.5:443", "loud")
        m.back()
        m.open(rack)
        assertEquals("sound 100", told())
    }

    @Test
    fun aSilentStreamDoesNotStopTheMusicOfThePhone() {
        plays(false)
        assertEquals(emptyList<String>(), phone)
        plays()
        plays()
        assertEquals("asked once", listOf("take"), phone)
        m.back()
        assertEquals(listOf("take", "leave"), phone)
        plays()
        assertEquals("no viewer, no sound", listOf("take", "leave"), phone)
    }

    @Test
    fun aCallPausesTheSoundAndItComesBack() {
        m.changeVolume(70, true)
        plays()
        m.focus(Focus.Paused)
        assertEquals("sound off", told())
        assertFalse("not muted by the user", m.muted)
        plays(false)
        m.focus(Focus.Gained)
        assertEquals("sound 70", told())
        assertNull(m.note)
    }

    @Test
    fun aStreamThatClosesDuringACallHasSoundTheNextTime() {
        plays()
        m.focus(Focus.Paused)
        m.stopped()
        assertEquals(listOf("take", "leave"), phone)
        m.focus(Focus.Lost)
        assertFalse("too late: this app has the speaker no more", m.muted)
        m.started()
        assertEquals("sound 100", told())
    }

    @Test
    fun anotherAppOrTheHeadphonesMuteThisStreamOnly() {
        for ((f, why) in listOf(Focus.Lost to "Another app plays now.", Focus.Unplugged to "The headphones are out.")) {
            plays()
            m.focus(f)
            assertEquals("sound off", told())
            assertTrue(m.muted)
            assertTrue(m.note!!.startsWith(why))
            assertEquals("leave", phone.last())
            m.back()
            m.open(rack)
            assertFalse("the choice of the user counts again", m.muted)
            assertEquals("sound 100", told())
        }
    }

    @Test
    fun unmuteTakesTheSpeakerBack() {
        plays()
        m.toggleMute()
        plays(false)
        m.toggleMute()
        assertEquals("sound 100", told())
        plays()
        assertEquals(listOf("take", "leave", "take"), phone)
    }

    @Test
    fun noSoundStartsDuringACall() {
        free = false
        plays()
        assertEquals("sound off", told())
        assertTrue(m.muted)
        assertTrue(m.note!!.contains("call"))
        plays()
        assertEquals("it does not ask again and again", listOf("take"), phone)
    }

    @Test
    fun theSoundInWords() {
        assertEquals("Volume 100 %", soundLine(m))
        m.toggleMute()
        assertEquals("Muted", soundLine(m))
        e.stream = """{"state":"Connected","sound":false}"""
        m.poll()
        assertEquals("This box sends no sound", soundLine(m))
    }

    @Test
    fun whatAndroidSaysInWords() {
        assertEquals(Focus.Gained, focusOf(AudioManager.AUDIOFOCUS_GAIN))
        assertEquals(Focus.Paused, focusOf(AudioManager.AUDIOFOCUS_LOSS_TRANSIENT))
        assertEquals(Focus.Lost, focusOf(AudioManager.AUDIOFOCUS_LOSS))
        assertNull("Android lowers the volume itself", focusOf(AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK))
    }

    @Test
    fun aBoxWithoutSoundSaysSo() {
        assertFalse(Json.stream("""{"state":"Connected","sound":false}""").sound)
        assertTrue("an engine that does not say it", Json.stream("""{"state":"Connected"}""").sound)
    }
}
