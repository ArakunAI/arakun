package com.arakun.wear

import android.app.Activity
import android.app.RemoteInput
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedback
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.colorResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.wear.compose.foundation.AmbientMode
import androidx.wear.compose.foundation.LocalAmbientModeManager
import androidx.wear.compose.foundation.LocalReduceMotion
import androidx.wear.compose.material3.MaterialTheme
import androidx.wear.compose.material3.Text
import androidx.wear.input.RemoteInputIntentHelper

/**
 * Whether the watch shows the app dimmed with the wrist down. Nothing moves
 * and nothing can be pressed then. The app does not ask for Always-On, so
 * this stays false until it does.
 */
@Composable
fun wristDown(): Boolean = LocalAmbientModeManager.current?.currentAmbientMode is AmbientMode.Ambient

/**
 * A session's mark, as the phone draws it (docs/design.md "Status"): an amber
 * dot needs you, a red one failed, a blue ring pulses while it works, and a
 * done session has none. Hidden from TalkBack: the row says the state.
 */
@Composable
fun StatusMark(status: SessionStatus, modifier: Modifier = Modifier) {
  val mark = modifier.size(8.dp).clearAndSetSemantics {}
  when (status) {
    SessionStatus.NeedsInput -> Box(mark.background(colorResource(R.color.accent), CircleShape))
    SessionStatus.Error -> Box(mark.background(colorResource(R.color.error), CircleShape))
    // Takes its place, so done rows line up with the others.
    SessionStatus.Idle -> Box(mark)
    SessionStatus.Working -> {
      val still = LocalReduceMotion.current || wristDown()
      val dim: State<Float>? = if (still) {
        null
      } else {
        rememberInfiniteTransition(label = "working").animateFloat(
          initialValue = 1f,
          targetValue = 0.35f,
          animationSpec = infiniteRepeatable(tween(600, easing = FastOutSlowInEasing), RepeatMode.Reverse),
          label = "working",
        )
      }
      Box(mark.graphicsLayer { alpha = dim?.value ?: 1f }.border(1.5.dp, colorResource(R.color.link), CircleShape))
    }
  }
}

/** A screen with only something to say, and maybe one thing to do. */
@Composable
fun Message(title: String, hint: String? = null, action: (@Composable () -> Unit)? = null) {
  Column(
    Modifier.fillMaxSize().padding(16.dp),
    verticalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterVertically),
    horizontalAlignment = Alignment.CenterHorizontally,
  ) {
    Text(title, style = MaterialTheme.typography.titleMedium, textAlign = TextAlign.Center)
    if (hint != null) Text(hint, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.text_subtle), textAlign = TextAlign.Center)
    action?.invoke()
  }
}

/** A tap on the wrist when something went, another when it did not. */
class Feel(private val haptics: HapticFeedback) {
  fun sent() = haptics.performHapticFeedback(HapticFeedbackType.Confirm)
  fun failed() = haptics.performHapticFeedback(HapticFeedbackType.Reject)
}

@Composable
fun rememberFeel(): Feel = Feel(LocalHapticFeedback.current)

private const val WORDS_KEY = "words"

/**
 * The system's input for words: voice first, then the keyboard. Returns what
 * opens it, given the label it shows; `onWords` gets what was said, trimmed.
 */
@Composable
fun rememberWordsInput(onWords: (String) -> Unit): (String) -> Unit {
  val launcher = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
    if (result.resultCode != Activity.RESULT_OK) return@rememberLauncherForActivityResult
    val text = result.data?.let { RemoteInput.getResultsFromIntent(it) }?.getCharSequence(WORDS_KEY)?.toString()?.trim()
    if (!text.isNullOrEmpty()) onWords(text)
  }
  return { label ->
    val intent = RemoteInputIntentHelper.createActionRemoteInputIntent()
    RemoteInputIntentHelper.putRemoteInputsExtra(intent, listOf(RemoteInput.Builder(WORDS_KEY).setLabel(label).build()))
    launcher.launch(intent)
  }
}
