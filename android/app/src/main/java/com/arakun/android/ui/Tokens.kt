// Generated from design/tokens.json by tools/design-tokens.py; do not edit.
// Theme.kt is where screens get their colors and type; it reads these.
package com.arakun.android.ui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

object Tokens {
    data class TypeStyle(val size: Int, val line: Int, val weight: Int)

    object Dark {
        val background = Color(0xFF0B0B0B)
        val sheet = Color(0xFF131313)
        val raised = Color(0xFF1A1A1A)
        val sunk = Color(0xFF0E0E0E)
        val text = Color(0xFFEBEBEB)
        val textMuted = Color(0xCCEBEBEB)
        val textSubtle = Color(0x99EBEBEB)
        val textFaint = Color(0x6BEBEBEB)
        val borderSubtle = Color(0x14EBEBEB)
        val border = Color(0x21EBEBEB)
        val borderStrong = Color(0x33EBEBEB)
        val fillRaised = Color(0x0AEBEBEB)
        val fillHover = Color(0x12EBEBEB)
        val fillSelected = Color(0x1FEBEBEB)
        val success = Color(0xFF3FB950)
        val error = Color(0xFFF85149)
        val attention = Color(0xFFD29922)
        val link = Color(0xFF86A6F2)
        val diffAdd = Color(0xFF6EE7B7)
        val diffDel = Color(0xFFFDA4AF)
        val diffAddBg = Color(0x2610B981)
        val diffDelBg = Color(0x26F43F5E)
        val accent = Color(0xFFFFB547)
        val onAccent = Color(0xFF0B0B0B)
        val accentInk = Color(0xFFFFB547)
        val agentClaude = Color(0xFFD97757)
        val scrim = Color(0x8C000000)
    }

    object Light {
        val background = Color(0xFFFFFFFF)
        val sheet = Color(0xFFFFFFFF)
        val raised = Color(0xFFF9F9F9)
        val sunk = Color(0xFFF5F5F5)
        val text = Color(0xFF121212)
        val textMuted = Color(0xF5121212)
        val textSubtle = Color(0xB8121212)
        val textFaint = Color(0x80121212)
        val borderSubtle = Color(0x14121212)
        val border = Color(0x21121212)
        val borderStrong = Color(0x33121212)
        val fillRaised = Color(0x0A121212)
        val fillHover = Color(0x12121212)
        val fillSelected = Color(0x1F121212)
        val success = Color(0xFF1A7F37)
        val error = Color(0xFFCF222E)
        val attention = Color(0xFF9A6700)
        val link = Color(0xFF3B5FC0)
        val diffAdd = Color(0xFF1A7F37)
        val diffDel = Color(0xFFCF222E)
        val diffAddBg = Color(0x1F2DA44E)
        val diffDelBg = Color(0x1FCF222E)
        val accent = Color(0xFFD47F00)
        val onAccent = Color(0xFF121212)
        val accentInk = Color(0xFF995C00)
        val agentClaude = Color(0xFFD97757)
        val scrim = Color(0x66000000)
    }

    /** The grays in place of Dark's and Light's when the system asks for more contrast. */
    object HighContrast {
        object Dark {
            val textMuted = Color(0xE6EBEBEB)
            val textSubtle = Color(0xCCEBEBEB)
            val textFaint = Color(0x9EEBEBEB)
            val borderSubtle = Color(0x3DEBEBEB)
            val border = Color(0x80EBEBEB)
            val borderStrong = Color(0xA8EBEBEB)
            val fillRaised = Color(0x0FEBEBEB)
            val fillHover = Color(0x1FEBEBEB)
            val fillSelected = Color(0x33EBEBEB)
        }
        object Light {
            val textMuted = Color(0xFF121212)
            val textSubtle = Color(0xF5121212)
            val textFaint = Color(0xBE121212)
            val borderSubtle = Color(0x3D121212)
            val border = Color(0x80121212)
            val borderStrong = Color(0xA8121212)
            val fillRaised = Color(0x0F121212)
            val fillHover = Color(0x1F121212)
            val fillSelected = Color(0x33121212)
        }
    }

    /** Which color each state takes, by name in Dark and Light. */
    object Status {
        val working = "link"
        val needsYou = "accent"
        val success = "success"
        val failed = "error"
        val attention = "attention"
    }

    object Family {
        val sans = "Geist"
        val mono = "Geist Mono"
    }

    object Radius {
        val sm = 4.dp
        val md = 8.dp
        val lg = 12.dp
        val xl = 16.dp
        val mSheet = 28.dp
    }

    object Space {
        val xxs = 2.dp
        val xs = 4.dp
        val sm = 6.dp
        val md = 8.dp
        val lg = 12.dp
        val xl = 16.dp
        val xxl = 24.dp
        val xxxl = 32.dp
    }

    object Size {
        val iconButton = 24.dp
        val control = 26.dp
        val button = 28.dp
        val menuRow = 30.dp
        val input = 32.dp
        val toolbar = 36.dp
        val bar = 40.dp
        val touch = 44.dp
    }

    object Text {
        val xs = 11.sp
        val sm = 12.sp
        val md = 13.sp
        val lg = 14.sp
        val title = 20.sp
        val mSub = 15.sp
        val mBody = 17.sp
        val mTitle = 22.sp
        val mLarge = 34.sp
        val pageBody = 16.sp
        val pageSection = 40.sp
    }

    /** Size and line height in sp. */
    object Style {
        val display = TypeStyle(32, 38, 600)
        val title = TypeStyle(20, 26, 600)
        val subtitle = TypeStyle(16, 22, 600)
        val heading = TypeStyle(14, 20, 600)
        val body = TypeStyle(13, 18, 400)
        val label = TypeStyle(12, 16, 500)
        val caption = TypeStyle(11, 14, 400)
        val overline = TypeStyle(11, 14, 500)
        val mono = TypeStyle(12, 18, 400)
    }

    /** Durations in milliseconds. */
    object Motion {
        val hover = 90
        val fast = 140
        val hoverOut = 150
        val base = 220
        val slow = 280
        val hold = 700
        val pulse = 1200
    }
}
