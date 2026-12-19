package com.arakun.wear

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.res.colorResource
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.wear.compose.foundation.lazy.ScalingLazyColumn
import androidx.wear.compose.foundation.lazy.ScalingLazyListScope
import androidx.wear.compose.foundation.lazy.items
import androidx.wear.compose.foundation.lazy.rememberScalingLazyListState
import androidx.wear.compose.material3.Button
import androidx.wear.compose.material3.Card
import androidx.wear.compose.material3.FilledTonalButton
import androidx.wear.compose.material3.Icon
import androidx.wear.compose.material3.ListHeader
import androidx.wear.compose.material3.MaterialTheme
import androidx.wear.compose.material3.RevealValue
import androidx.wear.compose.material3.SwipeToReveal
import androidx.wear.compose.material3.SwipeToRevealDefaults
import androidx.wear.compose.material3.Text
import androidx.wear.compose.material3.rememberRevealState
import kotlinx.coroutines.launch

/** The computer's sessions, grouped as the phone groups them. */
@Composable
fun SessionsScreen(phone: Phone, onOpen: (String) -> Unit, onNew: () -> Unit, onComputers: () -> Unit) {
  val snapshot by phone.snapshot.collectAsState()
  val needsUpdate by phone.needsUpdate.collectAsState()
  val reachable by phone.reachable.collectAsState()
  val s = snapshot
  when {
    needsUpdate -> Message(Strings.UPDATE)
    s == null -> Message(Strings.SIGN_IN, Strings.SIGN_IN_HINT)
    else -> SessionList(phone, s, reachable, onOpen, onNew, onComputers)
  }
}

@Composable
private fun SessionList(
  phone: Phone,
  s: WatchSnapshot,
  reachable: Boolean,
  onOpen: (String) -> Unit,
  onNew: () -> Unit,
  onComputers: () -> Unit,
) {
  val scope = rememberCoroutineScope()
  val feel = rememberFeel()
  val list = rememberScalingLazyListState()
  /** Why an answer from the list did not go. */
  var problem by remember { mutableStateOf<String?>(null) }
  val now = System.currentTimeMillis() / 1000
  val all = groups(s.sessions)
  // A phone or a computer from before new sessions sends no places.
  val canStart = !s.places.isNullOrEmpty()
  val scrolling = list.isScrollInProgress

  fun choose(row: WatchRow, call: String, allow: Boolean) {
    scope.launch {
      val answer = phone.send(WatchCommand.Choose(row.id, call, allow))
      problem = if (answer.ok) null else Strings.why(answer.why)
      if (answer.ok) feel.sent() else feel.failed()
    }
  }

  fun ScalingLazyListScope.section(key: String, heading: String, rows: List<WatchRow>) {
    if (rows.isEmpty()) return
    item(key = key) { ListHeader { Text(heading) } }
    items(rows, key = { it.id }) { row ->
      SessionRow(row, now, scrolling, onOpen = { onOpen(row.id) }, onChoose = { call, allow -> choose(row, call, allow) })
    }
  }

  // The last list stays while the phone is away, faded: it may be old.
  ScalingLazyColumn(modifier = Modifier.fillMaxSize().alpha(if (reachable) 1f else 0.6f), state = list) {
    item(key = "computer") {
      if (s.label != null) {
        // The computer's name opens the others, as the phone's does.
        ListHeader(Modifier.clickable(onClickLabel = Strings.COMPUTERS, role = Role.Button, onClick = onComputers)) {
          Text(s.computer ?: Strings.COMPUTERS, color = colorResource(if (s.online) R.color.accent else R.color.text_subtle))
        }
      } else {
        ListHeader { Text(s.computer ?: Strings.SESSIONS) }
      }
    }
    notice(s, reachable, now)?.let { line ->
      item(key = "notice") { Text(line, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.accent), textAlign = TextAlign.Center) }
    }
    if (!reachable) {
      item(key = "retry") {
        FilledTonalButton(onClick = { scope.launch { phone.send(WatchCommand.List) } }, modifier = Modifier.fillMaxWidth()) { Text(Strings.TRY_AGAIN) }
      }
    }
    problem?.let { line ->
      item(key = "problem") { Text(line, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.error), textAlign = TextAlign.Center) }
    }
    if (all.isEmpty) {
      if (s.online) {
        item(key = "empty") {
          Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(Strings.NO_SESSIONS, style = MaterialTheme.typography.titleSmall, textAlign = TextAlign.Center)
            Text(Strings.NO_SESSIONS_HINT, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.text_subtle), textAlign = TextAlign.Center)
          }
        }
      } else {
        item(key = "away") { Text(Strings.COMPUTER_OFFLINE_HINT, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.text_subtle), textAlign = TextAlign.Center) }
        if (s.label != null) {
          item(key = "computers") { FilledTonalButton(onClick = onComputers, modifier = Modifier.fillMaxWidth()) { Text(Strings.COMPUTERS) } }
        }
      }
    }
    section("needs", Strings.needsYou(all.needs.size), all.needs)
    section("working", Strings.WORKING, all.working)
    section("done", Strings.DONE, all.done)
    if (canStart) {
      item(key = "new") { Button(onClick = onNew, modifier = Modifier.fillMaxWidth()) { Text(Strings.NEW_SESSION) } }
    }
  }
}

/** A session's card. One that waits on a permission swipes to Allow and Deny. */
@Composable
private fun SessionRow(row: WatchRow, now: Long, scrolling: Boolean, onOpen: () -> Unit, onChoose: (call: String, allow: Boolean) -> Unit) {
  val call = row.call
  if (call == null) {
    RowCard(row, now, onOpen)
    return
  }
  val state = rememberRevealState()
  val scope = rememberCoroutineScope()
  fun choose(allow: Boolean) {
    onChoose(call, allow)
    scope.launch { state.animateTo(RevealValue.Covered) }
  }
  // Revealed buttons stay centered on the card only while it holds still.
  LaunchedEffect(scrolling) {
    if (scrolling && state.currentValue != RevealValue.Covered) state.animateTo(RevealValue.Covered)
  }
  SwipeToReveal(
    primaryAction = {
      PrimaryActionButton(
        onClick = { choose(true) },
        icon = { Icon(painterResource(R.drawable.tick), contentDescription = Strings.ALLOW) },
        text = { Text(Strings.ALLOW) },
        modifier = Modifier.height(SwipeToRevealDefaults.LargeActionButtonHeight),
        containerColor = colorResource(R.color.accent),
        contentColor = colorResource(R.color.on_accent),
      )
    },
    onSwipePrimaryAction = { choose(true) },
    secondaryAction = {
      SecondaryActionButton(
        onClick = { choose(false) },
        icon = { Icon(painterResource(R.drawable.cancel), contentDescription = Strings.DENY) },
        modifier = Modifier.height(SwipeToRevealDefaults.LargeActionButtonHeight),
        contentColor = colorResource(R.color.error),
      )
    },
    revealState = state,
  ) {
    // TalkBack can't swipe the card, so it offers the two as actions.
    RowCard(
      row,
      now,
      onOpen,
      Modifier.semantics {
        customActions = listOf(
          CustomAccessibilityAction(Strings.ALLOW) { choose(true); true },
          CustomAccessibilityAction(Strings.DENY) { choose(false); true },
        )
      },
    )
  }
}

@Composable
private fun RowCard(row: WatchRow, now: Long, onOpen: () -> Unit, modifier: Modifier = Modifier) {
  Card(onClick = onOpen, modifier = modifier.fillMaxWidth().semantics { stateDescription = Strings.status(row.status) }) {
    Row(verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
      StatusMark(row.status, Modifier.padding(top = 6.dp))
      Column {
        Text(row.title.ifEmpty { Strings.UNTITLED }, maxLines = 2, overflow = TextOverflow.Ellipsis)
        when (val l = line(row, now)) {
          is RowLine.Asks -> Text(l.text, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.accent), maxLines = 2, overflow = TextOverflow.Ellipsis)
          is RowLine.Failed -> Text(l.text, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.error), maxLines = 2, overflow = TextOverflow.Ellipsis)
          is RowLine.Quiet -> Text(l.text, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.text_subtle), maxLines = 1, overflow = TextOverflow.Ellipsis)
          null -> {}
        }
      }
    }
  }
}
