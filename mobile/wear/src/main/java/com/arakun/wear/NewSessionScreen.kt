package com.arakun.wear

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.colorResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.wear.compose.foundation.lazy.ScalingLazyColumn
import androidx.wear.compose.foundation.lazy.items
import androidx.wear.compose.foundation.lazy.rememberScalingLazyListState
import androidx.wear.compose.material3.CircularProgressIndicator
import androidx.wear.compose.material3.FilledTonalButton
import androidx.wear.compose.material3.ListHeader
import androidx.wear.compose.material3.MaterialTheme
import androidx.wear.compose.material3.Text
import kotlinx.coroutines.launch

/** Starts a session: pick where, say the prompt. `onStarted` gets the new session's id. */
@Composable
fun NewSessionScreen(phone: Phone, onStarted: (String) -> Unit) {
  val snapshot by phone.snapshot.collectAsState()
  val scope = rememberCoroutineScope()
  val feel = rememberFeel()
  var busy by remember { mutableStateOf(false) }
  var problem by remember { mutableStateOf<String?>(null) }
  /** The place picked, while the system's input asks for the prompt. */
  var picked by remember { mutableStateOf<WatchPlace?>(null) }

  fun start(place: WatchPlace, words: String) {
    val text = words.trim()
    if (text.isEmpty() || busy) return
    busy = true
    scope.launch {
      val answer = phone.send(WatchCommand.Start(place.path, text))
      busy = false
      val id = answer.id
      if (answer.ok && id != null) {
        onStarted(id)
      } else {
        problem = Strings.why(answer.why)
        feel.failed()
      }
    }
  }

  val prompt = rememberWordsInput { words -> picked?.let { start(it, words) } }
  val places = snapshot?.places.orEmpty()

  ScalingLazyColumn(modifier = Modifier.fillMaxSize(), state = rememberScalingLazyListState()) {
    item(key = "title") { ListHeader { Text(Strings.NEW_SESSION) } }
    if (busy) {
      item(key = "starting") {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
          CircularProgressIndicator(Modifier.size(20.dp))
          Text(Strings.STARTING)
        }
      }
    } else {
      problem?.let { line ->
        item(key = "problem") { Text(line, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.error), textAlign = TextAlign.Center) }
      }
      if (places.isEmpty()) {
        item(key = "none") { Text(Strings.NO_PLACES, color = colorResource(R.color.text_subtle), textAlign = TextAlign.Center) }
      } else {
        item(key = "where") { ListHeader { Text(Strings.WHERE_TO_START, style = MaterialTheme.typography.labelSmall) } }
      }
      items(places, key = { it.path }) { place ->
        // Picking a place opens the system's input for the prompt.
        FilledTonalButton(
          onClick = {
            picked = place
            prompt(Strings.PROMPT)
          },
          modifier = Modifier.fillMaxWidth(),
        ) { Text(title(place), maxLines = 2, overflow = TextOverflow.Ellipsis) }
      }
    }
  }
}
