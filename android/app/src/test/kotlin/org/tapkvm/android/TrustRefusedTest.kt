package org.tapkvm.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** A saved box is never trusted again with another certificate (Android audit, D177). */
class TrustRefusedTest {
    private val e = FakeEngine()
    private val m = AppModel(e, AtOnce, MapPrefs())

    @Test
    fun aRefusedTrustSaysWhyAndAsksNoSignIn() {
        e.trustRefused = "rack is on the list with another certificate. Remove the box first to trust this certificate."
        m.add("https://rack.lan/")
        m.accept()
        assertNull("no sign-in sheet", m.sheet)
        assertEquals(e.trustRefused, m.note)
    }
}
