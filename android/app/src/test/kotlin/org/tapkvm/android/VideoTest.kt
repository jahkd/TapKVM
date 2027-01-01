package org.tapkvm.android

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The video hardware that the engine gets, *Video decoding* in the settings, and a new surface for another decoder (D215). */
class VideoTest {
    private fun decoder(name: String, hardware: Boolean = true, lowLatency: Boolean = false, rate: (Int, Int) -> Int = { _, _ -> 60 }) =
        VideoDecoder(name, hardware, lowLatency, 96..4096, 96..2304, rate)

    @Test
    fun aHardwareDecoderWithLowLatencyComesFirst() {
        val soft = decoder("c2.android.avc.decoder", hardware = false, lowLatency = true)
        val plain = decoder("c2.maker.avc.decoder")
        val fast = decoder("c2.maker.avc.decoder.low_latency", lowLatency = true)
        val secret = decoder("c2.maker.avc.decoder.secure", lowLatency = true)
        assertEquals(listOf(fast, plain), hardwareDecoders(listOf(soft, secret, plain, fast)))
        assertEquals("the order of Android", listOf("c2.maker.avc.decoder", "c2.other"), hardwareDecoders(listOf(soft, plain, decoder("c2.other"))).map { it.name })
        assertEquals(emptyList<VideoDecoder>(), hardwareDecoders(listOf(soft, secret)))
    }

    /** D265: the engine tries each hardware of the device. */
    @Test
    fun theEngineGetsEachHardwareDecoder() {
        val all = listOf(decoder("c2.android.avc.decoder", hardware = false), decoder("plain"), decoder("x.secure"), decoder("fast", lowLatency = true), decoder("plain"), decoder("other"))
        val o = JSONObject(hardware(all))
        assertEquals("fast", o.getString("name"))
        val others = o.getJSONArray("others")
        assertEquals(listOf("plain", "other"), (0 until others.length()).map { others.getJSONObject(it).getString("name") })
        assertEquals("", hardware(all.take(1)))
        assertTrue(JSONObject(hardware(all, memory = true)).getBoolean("memory"))
    }

    @Test
    fun aDecoderThatAndroidCannotDescribeDoesNotHideTheOthers() {
        assertEquals(listOf(2, 4), eachThatAnswers(listOf(1, 0, 2)) { if (it == 0) error("no size") else it * 2 })
    }

    /** The rate that counts: what the maker measured, but a slow measurement does not rule 720p out. */
    @Test
    fun aSlowMeasurementLeavesTheSmallPicture() {
        assertEquals(60, usableRate(1920, 1080, 120.0, 60.0))
        assertEquals(20, usableRate(1920, 1080, 60.0, 20.0))
        assertEquals(30, usableRate(1280, 720, 60.0, 20.0))
        assertEquals(20, usableRate(1280, 720, 24.0, 20.0))
        assertEquals(60, usableRate(1280, 720, 60.0, null))
    }

    /** Some decoders take only sizes that 16 divides: 1088 lines for a picture with 1080. */
    @Test
    fun aSizeThatNeedsSixteensIsTaken() {
        assertEquals(1920 to 1088, sizeTaken(1920, 1080) { w, h -> w % 16 == 0 && h % 16 == 0 })
        assertEquals(1920 to 1080, sizeTaken(1920, 1080) { _, _ -> true })
        assertNull(sizeTaken(3840, 2160) { w, _ -> w <= 1920 })
    }

    @Test
    fun theEngineGetsTheRealLimits() {
        // 4K with 30 frames a second, nothing above, and one size that it does not take.
        val d = decoder("c2.maker.avc.decoder", lowLatency = true) { w, h -> if (w == 1920 && h == 1200) 0 else 3840 * 2160 * 30 / (w * h) }
        val o = JSONObject(limits(d))
        assertEquals("c2.maker.avc.decoder", o.getString("name"))
        assertTrue(o.getBoolean("lowLatency"))
        assertEquals(listOf(96, 96, 4096, 2304), listOf("minWidth", "minHeight", "maxWidth", "maxHeight").map(o::getInt))
        val modes = o.getJSONArray("modes").let { a -> (0 until a.length()).map { a.getJSONObject(it) } }.associate { it.getInt("width") to it.getInt("fps") }
        assertEquals(30, modes[3840])
        assertEquals(67, modes[2560])
        assertEquals(listOf(3840, 2560, 1920, 1280), modes.keys.toList())
        assertEquals("", limits(null))
    }

    @Test
    fun wrongColoursAreRememberedForThisAndroid() {
        val e = FakeEngine().apply { boxes = """[{"name":"rack","address":"192.0.2.5:443","signedIn":true,"tunnel":false,"status":"online"}]""" }
        val prefs = MapPrefs()
        fun app(android: String) = AppModel(e, AtOnce, prefs).also { it.system = android }
        val m = app("fydeos/13")
        var asked = 0
        m.lookAt = { done -> asked++; done(IntArray(32 * 18)) }
        m.chooseDecoding(Decoding.Hardware)
        m.poll()
        m.open(m.boxes[0])
        val hardware = """{"state":"Connected","width":1280,"height":720,"hardware":true}"""
        e.stream = hardware.replace("true}", "false}")
        repeat(20) { m.poll() }
        assertEquals("software is not checked", 0, asked)
        e.stream = hardware
        repeat(8) { m.poll() }
        assertFalse("right colours", m.wrongColours)
        e.look = { "memory" }
        repeat(4) { m.poll() }
        assertTrue(m.wrongColours)
        assertEquals("still the hardware", Decoding.Hardware, m.decoding)
        assertNull("nothing for the person to do", m.note)
        assertTrue("a new start knows it", app("fydeos/13").wrongColours)
        assertFalse("another Android gets a new try", app("fydeos/14").wrongColours)
        assertFalse(app("").wrongColours)
        assertTrue(JSONObject(limits(decoder("c2.maker.avc.decoder"), memory = true)).getBoolean("memory"))
        // Wrong in memory too.
        e.look = { "software" }
        repeat(4) { m.poll() }
        assertEquals(Decoding.Software, m.decoding)
        assertEquals("Software", prefs.map["decoding"])
        assertTrue(m.note!!.contains("wrong colours"))
        // A few looks for each stream, then no more.
        e.look = { "" }
        asked = 0
        m.chooseDecoding(Decoding.Hardware)
        m.open(m.boxes[0])
        repeat(200) { m.poll() }
        assertTrue("$asked", asked in 8..16)
    }

    @Test
    fun theBoxGetsDeviceDetailsOnlyAfterAConsent() {
        val prefs = MapPrefs()
        prefs.put("share-details", "yes") // the one switch of 1.7.1 promised that the box forgets
        val e = FakeEngine().also { it.boxes = """[{"name":"rack","address":"192.0.2.5:443","signedIn":true,"tunnel":false,"status":"online"},{"name":"den","address":"192.0.2.6:443","signedIn":true,"tunnel":false,"status":"online"}]""" }
        val m = AppModel(e, AtOnce, prefs)
        fun told() = e.calls.last { it.startsWith("shareDetails") }
        m.poll()
        m.chooseShareDetails(true)
        assertFalse("no box is open", m.shareDetails)
        m.open(m.boxes[0])
        assertFalse(m.shareDetails)
        assertEquals("shareDetails false", told())
        m.chooseShareDetails(true)
        assertEquals("shareDetails true", told())
        m.back()
        m.open(m.boxes[1])
        assertEquals("the other box has its own", "shareDetails false", told())
        m.back()
        val next = FakeEngine().also { it.boxes = e.boxes }
        val again = AppModel(next, AtOnce, prefs)
        again.poll()
        again.open(again.boxes[0])
        assertTrue(again.shareDetails)
        assertTrue("before the stream opens", next.calls.indexOf("shareDetails true") < next.calls.indexOfFirst { it.startsWith("open ") })
        again.chooseShareDetails(false)
        assertEquals("the box deletes them", "shareDetails false", next.calls.last())
        again.chooseShareDetails(true)
        again.back()
        again.open(Sheet.Remove(again.boxes[0].address, again.boxes[0].name))
        again.remove()
        again.open(again.boxes[0])
        assertFalse("a box that comes back asks again", again.shareDetails)
    }

    @Test
    fun theChoiceIsKeptAndTheEngineKnowsIt() {
        val e = FakeEngine()
        val prefs = MapPrefs()
        val m = AppModel(e, AtOnce, prefs)
        assertEquals(Decoding.Automatic, m.decoding)
        m.chooseDecoding(Decoding.Software)
        assertEquals("videoDecoding Software", e.calls.last())
        assertEquals("the name from before the third value", "Software", prefs.get("decoding", ""))
        m.open(Sheet.VideoDecoding)
        m.chooseDecoding(Decoding.Software)
        assertNull("the choice closes its sheet", m.sheet)
        val next = FakeEngine()
        assertEquals(Decoding.Software, AppModel(next, AtOnce, prefs).decoding)
        assertEquals("a new start tells it too", listOf("videoDecoding Software"), next.calls.filter { "video" in it })
        m.chooseDecoding(Decoding.Automatic)
        assertEquals("videoDecoding Automatic", e.calls.last())
        m.chooseDecoding(Decoding.Hardware)
        assertEquals("videoDecoding Hardware", e.calls.last())
        assertEquals(Decoding.Hardware, AppModel(FakeEngine(), AtOnce, prefs).decoding)
        prefs.put("decoding", "Quantum")
        assertEquals(Decoding.Automatic, AppModel(FakeEngine(), AtOnce, prefs).decoding)
    }

    @Test
    fun theHintSaysWhatAutomaticDoes() {
        assertEquals(listOf("Automatic", "Hardware", "Software"), Decoding.entries.map { it.label })
        // The choice is Hardware, but it failed: the sheet says what decodes now, and why.
        val failed = Json.stream("""{"state":"Connected","decoder":"OpenH264 (software). The hardware failed: no picture came"}""")
        assertEquals("In use now: OpenH264 (software). The hardware failed: no picture came", inUse(failed))
        assertEquals(null, inUse(StreamInfo()))
        assertTrue(decodingHint(false).startsWith("Automatic uses software on Android."))
        assertTrue(decodingHint(true).startsWith("Automatic uses the video hardware"))
        assertEquals("the engine says which one it is", decodingHint(false), AppModel(FakeEngine(), AtOnce, MapPrefs()).decodingHint)
    }

    /** The number stays when another box opens: without a change, the viewer keeps its surface. */
    @Test
    fun anotherNumberMakesANewSurface() {
        val e = FakeEngine()
        val m = AppModel(e, AtOnce, MapPrefs())
        e.boxes = """[{"name":"rack","address":"192.0.2.5:443","signedIn":true,"tunnel":false,"status":"online"}]"""
        m.poll()
        m.open(m.boxes.single())
        e.stream = """{"state":"Connected","width":1280,"height":720,"surface":3}"""
        m.poll()
        assertEquals(3, m.surface)
        m.back()
        m.open(m.boxes.single())
        assertEquals(3, m.surface)
    }

    /** The new view can have its surface before the old one says that its surface is gone. */
    @Test
    fun theEndOfAnOldSurfaceKeepsTheNewOne() {
        val got = mutableListOf<String?>()
        val now = CurrentSurface<String> { got += it }
        val (a, b) = Any() to Any()
        now.here(a, "one")
        now.here(a, "one")
        now.here(b, "two")
        now.gone(a)
        assertEquals(listOf("one", "one", "two"), got)
        now.gone(b)
        assertNull(got.last())
        now.gone(b)
        assertEquals(4, got.size)
        assertFalse(got.isEmpty())
    }
}
