package com.arakun.android.ui

import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

/**
 * Colors and corners come from the design tokens: no hex color and no
 * literal corner radius outside Tokens.kt (generated) and Theme.kt, as
 * phone/src/styles/tokens.test.ts checks the phone page.
 */
class TokenLintTest {
    private val allowed = setOf("Tokens.kt", "Theme.kt")

    @Test
    fun screensTakeColorsAndCornersFromTheTokens() {
        val root = File(System.getProperty("sources") ?: "src/main/java")
        val files = root.walkTopDown().filter { it.isFile && it.extension == "kt" }.toList()
        assertTrue(files.any { it.name == "Theme.kt" }, "no sources under $root")
        val found = files.filter { it.name !in allowed }.flatMap { f ->
            f.readLines().mapIndexedNotNull { i, line ->
                offTokens(line)?.let { "${f.relativeTo(root)}:${i + 1}: $it" }
            }
        }
        assertEquals(emptyList(), found, "Take these from Palette, Radius or Tokens instead")
    }

    @Test
    fun theLintCatchesHexColorsAndLiteralRadii() {
        listOf(
            "Box(Modifier.background(Color(0xFF161616)))",
            "val ink = \"#F2F2F2\"",
            "shape = RoundedCornerShape(6.dp)",
            "RoundedCornerShape(topStart = 16.dp, topEnd = 16.dp)",
            "RoundedCornerShape(50)",
            "CornerSize(4.dp)",
        ).forEach { assertTrue(offTokens(it) != null, it) }
        listOf(
            "RoundedCornerShape(Radius.card)",
            "RoundedCornerShape(topStart = Radius.sheet, topEnd = Radius.sheet)",
            "Box(Modifier.background(c.raised, CircleShape))",
            "drawRoundRect(c.line, cornerRadius = CornerRadius(r))",
            "c.accent.copy(alpha = 0.35f)",
        ).forEach { assertEquals(null, offTokens(it), it) }
    }

    private companion object {
        val hexColor = Regex("""Color\(\s*0x[0-9A-Fa-f]{6,8}|#[0-9A-Fa-f]{6}(?:[0-9A-Fa-f]{2})?\b""")
        val literalRadius = Regex("""(?:RoundedCornerShape|CornerSize)\((?:[^()]*=\s*)?\s*\d""")

        /** What on the line is off the tokens, or null. */
        fun offTokens(line: String): String? =
            (hexColor.find(line) ?: literalRadius.find(line))?.value
    }
}
