package org.tapkvm.android

import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith

/** Android's own org.json reads a JSON null as the word "null" (the JVM tests use another org.json). */
@RunWith(AndroidJUnit4::class)
class JsonOnAndroidTest {
    @Test
    fun aValueTheEngineLeavesOutIsEmptyNotTheWordNull() {
        val s = Json.stream("""{"state":"Connected","route":null,"note":null,"details":null,"ended":null}""")
        assertEquals("", s.note)
        assertEquals("", s.route)
        assertEquals("", s.details)
        assertEquals(null, s.ended)
    }
}
