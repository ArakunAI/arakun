package com.arakun.android.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay

/** How long a read may take before the loading row shows: most finish by then. */
private const val LOADING_AFTER_MS = 400L

/**
 * A read under way, as docs/design.md has it: nothing for the first 400 ms,
 * then a small spinner and what is being read, as a verb ("Reading sessions").
 */
@Composable
fun LoadingRow(text: String, modifier: Modifier = Modifier) {
    var shown by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay(LOADING_AFTER_MS)
        shown = true
    }
    if (!shown) return
    val c = Palette.current
    Row(
        modifier.fillMaxWidth().padding(vertical = 48.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CircularProgressIndicator(Modifier.size(16.dp), color = c.textMuted, strokeWidth = 2.dp)
        Text(text, style = Type.callout, color = c.textMuted)
    }
}

/**
 * Nothing here yet: the mascot, one heading that says what is missing, one
 * line that says how to add one, and at most one button.
 */
@Composable
fun EmptyState(mood: Mood, heading: String, line: String, action: (@Composable () -> Unit)? = null) {
    val c = Palette.current
    Column(
        Modifier.fillMaxWidth().padding(vertical = 48.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Mascot(mood, 110.dp)
        Text(heading, style = Type.title, textAlign = TextAlign.Center)
        Text(line, style = Type.callout, color = c.textMuted, textAlign = TextAlign.Center)
        action?.invoke()
    }
}
