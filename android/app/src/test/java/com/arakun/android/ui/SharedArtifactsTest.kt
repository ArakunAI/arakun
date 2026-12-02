package com.arakun.android.ui

import com.arakun.kit.SharedArtifact
import kotlin.test.Test
import kotlin.test.assertEquals

/** What a shared artifact's row says under its title, in the phone page's words. */
class SharedArtifactsTest {
    private val now = 1_763_000_000_000L

    private fun shared(createdAt: Long, size: Long = 1_572_864) =
        SharedArtifact("a", "https://artifacts.arakun.dev/a", "Quarterly numbers", size, createdAt)

    @Test
    fun saysWhenItWasSharedAndItsSize() {
        assertEquals("Shared 2h ago · 1.5 MB", shareLine(shared(now / 1000 - 7200), now))
        assertEquals("Shared just now · 900 B", shareLine(shared(now / 1000 - 5, 900), now))
        // An older service that sends no time.
        assertEquals("Shared · 2 KB", shareLine(shared(0, 1536), now))
    }
}
