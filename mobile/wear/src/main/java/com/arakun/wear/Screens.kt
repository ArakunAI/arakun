package com.arakun.wear

import android.app.Activity
import android.app.RemoteInput
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.colorResource
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.wear.compose.foundation.lazy.ScalingLazyColumn
import androidx.wear.compose.foundation.lazy.items
import androidx.wear.compose.foundation.lazy.rememberScalingLazyListState
import androidx.wear.compose.material3.Button
import androidx.wear.compose.material3.Card
import androidx.wear.compose.material3.CircularProgressIndicator
import androidx.wear.compose.material3.ListHeader
import androidx.wear.compose.material3.MaterialTheme
import androidx.wear.compose.material3.Text
import androidx.wear.input.RemoteInputIntentHelper
import kotlinx.coroutines.launch

/** The dot beside a session: the phone's colors for each state. */
@Composable
private fun statusColor(s: SessionStatus): Color = colorResource(
  when (s) {
    SessionStatus.Working -> R.color.accent
    SessionStatus.NeedsInput -> R.color.attention
    SessionStatus.Error -> R.color.error
    SessionStatus.Idle -> R.color.success
  },
)

/** The computer's sessions, waiting ones first, as the phone ordered them. */
@Composable
fun SessionsScreen(phone: Phone, onOpen: (WatchRow) -> Unit) {
  val snapshot by phone.snapshot.collectAsState()
  val needsUpdate by phone.needsUpdate.collectAsState()
  val s = snapshot
  when {
    needsUpdate -> Message(Strings.UPDATE, null)
    s == null -> Message(Strings.SIGN_IN, Strings.SIGN_IN_HINT)
    else -> ScalingLazyColumn(modifier = Modifier.fillMaxSize(), state = rememberScalingLazyListState()) {
      item { ListHeader { Text(s.computer ?: Strings.SESSIONS) } }
      freshness(s, System.currentTimeMillis() / 1000)?.let { line ->
        item { Text(line, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.text_subtle)) }
      }
      if (s.sessions.isEmpty()) item { Text(Strings.NO_SESSIONS, color = colorResource(R.color.text_subtle)) }
      items(s.sessions, key = { it.id }) { row -> SessionRow(row, onClick = { onOpen(row) }) }
    }
  }
}

@Composable
private fun SessionRow(row: WatchRow, onClick: () -> Unit) {
  Card(
    onClick = onClick,
    modifier = Modifier.fillMaxWidth().semantics { stateDescription = Strings.status(row.status) },
  ) {
    Row(verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
      Box(Modifier.padding(top = 6.dp).size(8.dp).background(statusColor(row.status), CircleShape))
      Column {
        Text(row.title.ifEmpty { Strings.UNTITLED }, maxLines = 2, overflow = TextOverflow.Ellipsis)
        when {
          row.asks != null -> Text(row.asks, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.attention), maxLines = 2, overflow = TextOverflow.Ellipsis)
          row.project != null -> Text(row.project, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.text_subtle), maxLines = 1)
        }
      }
    }
  }
}

/** A screen with only something to say. */
@Composable
private fun Message(title: String, hint: String?) {
  Column(Modifier.fillMaxSize().padding(16.dp), verticalArrangement = Arrangement.Center, horizontalAlignment = Alignment.CenterHorizontally) {
    Text(title, style = MaterialTheme.typography.titleMedium, textAlign = TextAlign.Center)
    if (hint != null) Text(hint, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.text_subtle), textAlign = TextAlign.Center)
  }
}

private const val REPLY_KEY = "reply"

/** One session: its last entries, what it asks, and a reply by voice. */
@Composable
fun SessionScreen(phone: Phone, id: String, title: String) {
  val session by phone.session.collectAsState()
  val scope = rememberCoroutineScope()
  val list = rememberScalingLazyListState()
  var busy by remember { mutableStateOf(false) }
  var problem by remember { mutableStateOf<String?>(null) }
  /** The command that failed, which Try again sends again. */
  var failed by remember { mutableStateOf<WatchCommand?>(null) }
  var confirmStop by remember { mutableStateOf(false) }

  fun run(command: WatchCommand) {
    // One command at a time: a second tap while the phone answers is dropped.
    if (busy) return
    busy = true
    scope.launch {
      val reply = phone.send(command)
      busy = false
      if (reply.ok) {
        problem = null
        failed = null
      } else {
        problem = Strings.why(reply.why)
        // A gone session or an answered question has nothing to try again.
        failed = if (reply.why == Why.Offline) command else null
      }
    }
  }

  // Voice first, then the keyboard: the system's input for a reply.
  val input = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
    if (result.resultCode != Activity.RESULT_OK) return@rememberLauncherForActivityResult
    val text = result.data?.let { RemoteInput.getResultsFromIntent(it) }?.getCharSequence(REPLY_KEY)?.toString()?.trim()
    val s = session
    if (text.isNullOrEmpty() || s == null) return@rememberLauncherForActivityResult
    // A free-text question takes the words as its answer; otherwise they are a prompt.
    val ask = s.ask
    run(if (ask?.kind == AskKind.Reply && ask.call != null) WatchCommand.AnswerWords(s.id, ask.call, text) else WatchCommand.Send(s.id, text))
  }

  DisposableEffect(id) {
    phone.open(id)
    run(WatchCommand.Open(id))
    onDispose {
      phone.close()
      scope.launch { phone.send(WatchCommand.Close(id)) }
    }
  }

  val s = session
  LaunchedEffect(s?.entries?.lastOrNull()?.n) {
    if (s != null) list.animateScrollToItem(s.entries.size)
  }

  ScalingLazyColumn(modifier = Modifier.fillMaxSize(), state = list) {
    item { ListHeader { Text(title.ifEmpty { Strings.UNTITLED }, maxLines = 2, overflow = TextOverflow.Ellipsis) } }
    if (s == null) {
      item { CircularProgressIndicator() }
    } else {
      items(s.entries, key = { it.n }) { EntryRow(it) }
      s.ask?.let { ask ->
        item { Text(ask.text, style = MaterialTheme.typography.titleSmall, color = colorResource(R.color.attention)) }
        if (ask.kind == AskKind.Phone) item { Text(Strings.ON_PHONE, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.text_subtle)) }
        val call = ask.call
        if (call != null && (ask.kind == AskKind.Permission || ask.kind == AskKind.Question)) {
          items(ask.options.orEmpty(), key = { "option:${it.id}" }) { option ->
            Button(onClick = { run(WatchCommand.Answer(s.id, call, option.id)) }, modifier = Modifier.fillMaxWidth()) { Text(option.label) }
          }
        }
      }
      item {
        Button(
          onClick = {
            val intent = RemoteInputIntentHelper.createActionRemoteInputIntent()
            RemoteInputIntentHelper.putRemoteInputsExtra(intent, listOf(RemoteInput.Builder(REPLY_KEY).setLabel(Strings.REPLY).build()))
            input.launch(intent)
          },
          modifier = Modifier.fillMaxWidth(),
        ) { Text(Strings.REPLY) }
      }
      if (s.status == SessionStatus.Working) {
        item {
          // Two taps, as Stop on the phone asks for.
          Button(
            onClick = {
              if (confirmStop) {
                confirmStop = false
                run(WatchCommand.Stop(s.id))
              } else {
                confirmStop = true
              }
            },
            modifier = Modifier.fillMaxWidth(),
          ) { Text(if (confirmStop) Strings.STOP_CONFIRM else Strings.STOP, color = colorResource(R.color.error)) }
        }
      }
    }
    problem?.let { line ->
      item { Text(line, color = colorResource(R.color.error)) }
      failed?.let { command -> item { Button(onClick = { run(command) }, modifier = Modifier.fillMaxWidth()) { Text(Strings.TRY_AGAIN) } } }
    }
  }
}

@Composable
private fun EntryRow(entry: WatchEntry) {
  when (entry.kind) {
    EntryKind.User -> Text(
      entry.text,
      color = colorResource(R.color.on_accent),
      modifier = Modifier.fillMaxWidth().background(colorResource(R.color.accent), RoundedCornerShape(12.dp)).padding(8.dp),
    )
    EntryKind.Agent -> Text(entry.text, modifier = Modifier.fillMaxWidth())
    EntryKind.Tool, EntryKind.Notice -> Text(entry.text, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.text_faint), maxLines = 2, overflow = TextOverflow.Ellipsis)
    EntryKind.Thought -> Text(Strings.THINKING, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.text_faint))
  }
}
