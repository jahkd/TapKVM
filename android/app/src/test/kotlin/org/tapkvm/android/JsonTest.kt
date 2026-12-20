package org.tapkvm.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class JsonTest {
    @Test
    fun aValueTheEngineLeavesOutIsEmptyNotTheWordNull() {
        val s = Json.stream("""{"state":"Connected","route":null,"note":null,"ended":null,"width":1280,"height":1024}""")
        assertEquals("", s.note)
        assertEquals("", s.route)
        assertNull(s.ended)
        assertEquals(1280, s.width)
    }

    @Test
    fun anErrorFromTheEngineIsAFailureWithItsText() {
        assertEquals("Not a pairing code.", Json.pairLink("""{"error":"Not a pairing code."}""").exceptionOrNull()?.message)
    }
}
