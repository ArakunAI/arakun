package com.arakun.kit

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class ArakunHostTest {
    @Test
    fun theDevNamesBecomeTheAiNames() {
        assertEquals("https://app.arakun.ai", ArakunHost.canonical("https://app.arakun.dev"))
        assertEquals("https://arakun.ai", ArakunHost.canonical("https://arakun.dev/"))
        for (name in listOf("www", "app", "artifacts", "canvas", "teams", "doop")) {
            assertEquals("$name.arakun.ai", ArakunHost.canonical("$name.arakun.dev"))
        }
    }

    @Test
    fun theAiNamesStayAsTheyAre() {
        assertEquals("https://app.arakun.ai", ArakunHost.canonical("https://app.arakun.ai"))
        assertEquals("artifacts.arakun.ai", ArakunHost.canonical("artifacts.arakun.ai"))
    }

    @Test
    fun caseTheTrailingSlashAndThePort443AreDropped() {
        assertEquals("https://app.arakun.ai", ArakunHost.canonical(" HTTPS://App.Arakun.DEV:443/ "))
        assertEquals("http://localhost:8787", ArakunHost.canonical("http://localhost:8787/"))
        // 443 is only the default port of https.
        assertEquals("http://localhost:443", ArakunHost.canonical("http://localhost:443"))
    }

    @Test
    fun aQueryOrFragmentRightAfterTheHostKeepsTheAlias() {
        assertEquals("https://app.arakun.ai?x=1", ArakunHost.canonical("https://app.arakun.dev?x=1"))
        assertEquals("https://app.arakun.ai#p=1", ArakunHost.canonical("https://app.arakun.dev#p=1"))
    }

    @Test
    fun aPathKeepsItsCase() {
        assertEquals(
            "https://artifacts.arakun.ai/AbCdEf",
            ArakunHost.canonical("https://artifacts.arakun.dev/AbCdEf"),
        )
    }

    @Test
    fun aRelayLabelHostIsLeftAlone() {
        assertEquals("https://lmx5lt63vsxoyes4.arakun.dev", ArakunHost.canonical("https://lmx5lt63vsxoyes4.arakun.dev/"))
    }

    @Test
    fun lookalikesAreNotArakun() {
        assertEquals("https://app.arakun.dev.evil.com", ArakunHost.canonical("https://app.arakun.dev.evil.com"))
        assertEquals("https://evilarakun.dev", ArakunHost.canonical("https://evilarakun.dev"))
        assertEquals("https://x.app.arakun.dev", ArakunHost.canonical("https://x.app.arakun.dev"))
        assertFalse(ArakunHost.same("https://app.arakun.dev.evil.com", "https://app.arakun.ai"))
        assertFalse(ArakunHost.same("https://app.arakun.dev@evil.com", "https://app.arakun.ai"))
    }

    @Test
    fun bothNamesAreTheSameServer() {
        assertTrue(ArakunHost.same("https://app.arakun.dev", "https://app.arakun.ai/"))
        assertTrue(ArakunHost.same("https://app.arakun.ai", "https://APP.arakun.dev:443"))
        assertFalse(ArakunHost.same("https://app.arakun.dev", "https://artifacts.arakun.ai"))
        assertFalse(ArakunHost.same("http://app.arakun.dev", "https://app.arakun.ai"))
    }
}
