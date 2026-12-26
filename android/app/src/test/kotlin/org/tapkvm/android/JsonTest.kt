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
    fun aTunnelToAnotherBoxHasItsOwnWords() {
        fun label(status: String) = Json.boxes("""[{"name":"rack","address":"192.0.2.5:443","status":"$status"}]""").single().status.label
        assertEquals("Its tunnel leads to another box", label("other"))
        assertEquals(listOf("Online", "Offline", "Checking"), listOf("online", "offline", "unknown").map(::label))
    }

    @Test
    fun anErrorFromTheEngineIsAFailureWithItsText() {
        assertEquals("Not a pairing code.", Json.pairLink("""{"error":"Not a pairing code."}""").exceptionOrNull()?.message)
    }
}
