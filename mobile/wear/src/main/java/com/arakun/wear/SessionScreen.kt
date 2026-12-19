package com.arakun.wear

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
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
import androidx.compose.ui.res.colorResource
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.wear.compose.foundation.lazy.ScalingLazyListScope
import androidx.wear.compose.foundation.lazy.ScalingLazyColumn
import androidx.wear.compose.foundation.lazy.items
import androidx.wear.compose.foundation.lazy.rememberScalingLazyListState
import androidx.wear.compose.material3.AlertDialog
import androidx.wear.compose.material3.AlertDialogDefaults
import androidx.wear.compose.material3.Button
import androidx.wear.compose.material3.ButtonDefaults
import androidx.wear.compose.material3.CircularProgressIndicator
import androidx.wear.compose.material3.Dialog
import androidx.wear.compose.material3.FilledTonalButton
import androidx.wear.compose.material3.Icon
import androidx.wear.compose.material3.IconButtonDefaults
import androidx.wear.compose.material3.ListHeader
import androidx.wear.compose.material3.MaterialTheme
import androidx.wear.compose.material3.Text
import kotlinx.coroutines.launch

/** One session: its last entries, what it asks, and a reply. */
@Composable
fun SessionScreen(phone: Phone, id: String, title: String) {
  val session by phone.session.collectAsState()
  val scope = rememberCoroutineScope()
  val feel = rememberFeel()
  val list = rememberScalingLazyListState()
  val buttons = !wristDown()
  var busy by remember { mutableStateOf(false) }
  var problem by remember { mutableStateOf<String?>(null) }
  /** The command that failed, which Try again sends again. */
  var failed by remember { mutableStateOf<WatchCommand?>(null) }
  var replying by remember { mutableStateOf(false) }
  var confirmStop by remember { mutableStateOf(false) }

  fun run(command: WatchCommand) {
    // One command at a time: a second tap while the phone answers is dropped.
    if (busy) return
    busy = true
    scope.launch {
      val answer = phone.send(command)
      busy = false
      // Opening is not something the person did: no tap for it.
      val silent = command is WatchCommand.Open
      if (answer.ok) {
        problem = null
        failed = null
        if (!silent) feel.sent()
      } else {
        problem = Strings.why(answer.why)
        failed = if (canRetry(answer.why)) command else null
        feel.failed()
      }
    }
  }

  fun say(words: String) {
    replying = false
    val s = session ?: return
    reply(words, s)?.let { run(it) }
  }

  val dictate = rememberWordsInput { say(it) }

  DisposableEffect(id) {
    phone.open(id)
    run(WatchCommand.Open(id))
    onDispose {
      phone.close()
      // Not the screen's scope, which ends with it: the phone should still hear this.
      phone.closeLater(id)
    }
  }

  val s = session
  // The newest entry is at the bottom, and that is where the screen opens.
  LaunchedEffect(s?.entries?.lastOrNull()?.n) {
    if (s != null) list.animateScrollToItem(s.entries.size)
  }

  ScalingLazyColumn(modifier = Modifier.fillMaxSize(), state = list) {
    item(key = "title") {
      ListHeader { Text((s?.title ?: title).ifEmpty { Strings.UNTITLED }, maxLines = 2, overflow = TextOverflow.Ellipsis) }
    }
    if (s != null) {
      items(s.entries, key = { it.n }) { EntryRow(it) }
      if (s.status == SessionStatus.Working) item(key = "working") { WorkingLine() }
      if (s.queue > 0) item(key = "queue") { Faint(Strings.queued(s.queue)) }
      s.ask?.let { ask -> askCard(ask, buttons) { option, call -> run(WatchCommand.Answer(s.id, call, option.id)) } }
      if (buttons) {
        item(key = "reply") { FilledTonalButton(onClick = { replying = true }, modifier = Modifier.fillMaxWidth()) { Text(Strings.REPLY) } }
        if (s.status == SessionStatus.Working) {
          item(key = "stop") {
            FilledTonalButton(
              onClick = { confirmStop = true },
              modifier = Modifier.fillMaxWidth(),
              colors = ButtonDefaults.filledTonalButtonColors(contentColor = colorResource(R.color.error)),
            ) { Text(Strings.STOP) }
          }
        }
      }
    } else if (problem == null) {
      item(key = "loading") { CircularProgressIndicator() }
    }
    problem?.let { line ->
      item(key = "problem") { Text(line, color = colorResource(R.color.error)) }
      failed?.let { command ->
        item(key = "retry") { FilledTonalButton(onClick = { run(command) }, modifier = Modifier.fillMaxWidth()) { Text(Strings.TRY_AGAIN) } }
      }
    }
  }

  Dialog(visible = replying, onDismissRequest = { replying = false }) {
    // The question the words answer, when the session asked one that takes words.
    val asks = session?.ask?.takeIf { it.kind == AskKind.Reply }?.text
    ReplyScreen(asks = asks, onDictate = { dictate(asks ?: Strings.REPLY) }, onWords = { say(it) })
  }

  AlertDialog(
    visible = confirmStop,
    onDismissRequest = { confirmStop = false },
    title = { Text(Strings.STOP_TITLE) },
    confirmButton = {
      AlertDialogDefaults.ConfirmButton(
        onClick = {
          confirmStop = false
          run(WatchCommand.Stop(id))
        },
        colors = IconButtonDefaults.filledIconButtonColors(containerColor = colorResource(R.color.error), contentColor = colorResource(R.color.on_accent)),
      ) { Icon(painterResource(R.drawable.tick), contentDescription = Strings.STOP) }
    },
    dismissButton = {
      AlertDialogDefaults.DismissButton(onClick = { confirmStop = false }) {
        Icon(painterResource(R.drawable.cancel), contentDescription = Strings.CANCEL)
      }
    },
  )
}

@Composable
private fun EntryRow(entry: WatchEntry) {
  when (entry.kind) {
    // The person's own words: a bubble on the right, as in a chat.
    EntryKind.User -> Box(Modifier.fillMaxWidth().padding(start = 20.dp), contentAlignment = Alignment.CenterEnd) {
      Text(
        entry.text,
        modifier = Modifier.background(colorResource(R.color.raised), RoundedCornerShape(14.dp)).padding(horizontal = 9.dp, vertical = 6.dp),
      )
    }
    EntryKind.Agent -> Text(entry.text, modifier = Modifier.fillMaxWidth())
    EntryKind.Tool, EntryKind.Notice -> Text(entry.text, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.text_faint), maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.fillMaxWidth())
    EntryKind.Thought -> Faint(Strings.THINKING)
  }
}

@Composable
private fun Faint(text: String) {
  Text(text, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.text_faint), modifier = Modifier.fillMaxWidth())
}

@Composable
private fun WorkingLine() {
  Row(
    Modifier.fillMaxWidth().semantics(mergeDescendants = true) {},
    verticalAlignment = Alignment.CenterVertically,
    horizontalArrangement = Arrangement.spacedBy(6.dp),
  ) {
    StatusMark(SessionStatus.Working)
    Text(Strings.WORKING, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.link))
  }
}

/** What the session waits on, in a card, with its buttons under it. With the wrist down they go. */
private fun ScalingLazyListScope.askCard(ask: WatchAsk, buttons: Boolean, answer: (WatchOption, String) -> Unit) {
  item(key = "ask") {
    val accent = colorResource(R.color.accent)
    val shape = RoundedCornerShape(14.dp)
    Column(
      Modifier.fillMaxWidth()
        .background(accent.copy(alpha = 0.1f), shape)
        .border(1.dp, accent.copy(alpha = 0.45f), shape)
        .padding(horizontal = 9.dp, vertical = 7.dp),
      verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
      Text(ask.text)
      if (ask.kind == AskKind.Phone) Text(Strings.ON_PHONE, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.text_subtle))
    }
  }
  val call = ask.call
  if (!buttons || call == null || (ask.kind != AskKind.Permission && ask.kind != AskKind.Question)) return
  val main = mainOption(ask)
  if (main != null) {
    item(key = "option:${main.id}") { Button(onClick = { answer(main, call) }, modifier = Modifier.fillMaxWidth()) { Text(main.label) } }
  }
  items(ask.options.orEmpty().filter { it != main }, key = { "option:${it.id}" }) { option ->
    FilledTonalButton(
      onClick = { answer(option, call) },
      modifier = Modifier.fillMaxWidth(),
      colors = if (option.denies) ButtonDefaults.filledTonalButtonColors(contentColor = colorResource(R.color.error)) else ButtonDefaults.filledTonalButtonColors(),
    ) { Text(option.label) }
  }
}
