package org.tapkvm.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The permissions page (D228): before the first use, and in Settings. */
class PermissionsTest {
    private val e = FakeEngine()
    private val prefs = MapPrefs()
    private fun start(permits: Map<Permit, Boolean>) = AppModel(e, AtOnce, prefs).also {
        it.permits(permits)
        it.firstStart()
    }
    private val android13 = mapOf(Permit.Notifications to false, Permit.Camera to false)
    private val android17 = mapOf(Permit.Nearby to false) + android13

    @Test
    fun theFirstStartExplainsAndLaterStartsDoNotAskAgain() {
        val m = start(android17)
        assertEquals(Screen.Permissions(first = true), m.screen)
        m.permissionsSeen()
        assertEquals(Screen.Boxes, m.screen)
        assertTrue("the search for boxes starts", e.watching)
        val later = start(android17)
        assertEquals("a refusal is an answer", Screen.Boxes, later.screen)
        assertEquals("the list says it", LocalNetwork.Off, later.localNetwork)
    }

    @Test
    fun backOnTheFirstPageIsContinue() {
        val m = start(android13)
        assertEquals("Android 13 to 16 have no question for the network", LocalNetwork.Allowed, m.localNetwork)
        assertTrue(m.back())
        assertEquals(Screen.Boxes, m.screen)
        assertEquals(Screen.Boxes, start(android13).screen)
    }

    @Test
    fun withNothingToAskThereIsNoFirstPage() {
        assertEquals(Screen.Boxes, start(android17.mapValues { true }).screen)
        assertEquals("the scanner asks for the camera", Screen.Boxes, start(mapOf(Permit.Notifications to true, Permit.Camera to false)).screen)
    }

    @Test
    fun theFirstPageAlsoAsksToInstallUpdates() {
        assertEquals(Screen.Permissions(first = true), start(mapOf(Permit.Updates to false)).screen)
        assertEquals(Screen.Boxes, start(mapOf(Permit.Updates to true)).screen)
    }

    @Test
    fun anAnswerShowsAtOnceAndTheSearchStartsAgain() {
        val m = start(android17)
        val asked = mutableListOf<Permit>()
        m.askPermit = { asked += it }
        m.askPermit(Permit.Nearby)
        assertEquals(listOf(Permit.Nearby), asked)
        assertFalse("refresh" in e.calls)
        m.permits(android17 + (Permit.Nearby to true))
        assertEquals(Screen.Permissions(first = true), m.screen)
        assertEquals(true, m.permits[Permit.Nearby])
        assertTrue("refresh" in e.calls)
    }

    @Test
    fun thePageInSettingsGoesBackThere() {
        val m = start(emptyMap())
        m.settings()
        m.show(Screen.Permissions(first = false))
        m.back()
        assertEquals(Screen.Settings, m.screen)
    }
}
