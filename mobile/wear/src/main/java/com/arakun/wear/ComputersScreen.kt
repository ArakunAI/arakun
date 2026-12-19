package com.arakun.wear

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.colorResource
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.wear.compose.foundation.lazy.ScalingLazyColumn
import androidx.wear.compose.foundation.lazy.items
import androidx.wear.compose.foundation.lazy.rememberScalingLazyListState
import androidx.wear.compose.material3.CircularProgressIndicator
import androidx.wear.compose.material3.FilledTonalButton
import androidx.wear.compose.material3.Icon
import androidx.wear.compose.material3.ListHeader
import androidx.wear.compose.material3.MaterialTheme
import androidx.wear.compose.material3.Text
import kotlinx.coroutines.launch

/**
 * The account's computers. Picking one changes the phone's pick too: the
 * phone and its watch always show the same computer.
 */
@Composable
fun ComputersScreen(phone: Phone, onDone: () -> Unit) {
  val snapshot by phone.snapshot.collectAsState()
  val scope = rememberCoroutineScope()
  /** The computer being picked, while the phone switches. */
  var busy by remember { mutableStateOf<String?>(null) }
  var problem by remember { mutableStateOf<String?>(null) }

  LaunchedEffect(Unit) {
    val answer = phone.send(WatchCommand.Computers)
    if (!answer.ok) problem = Strings.why(answer.why)
  }

  fun pick(computer: WatchComputer) {
    if (computer.label == snapshot?.label) return onDone()
    busy = computer.label
    scope.launch {
      val answer = phone.send(WatchCommand.Pick(computer.label))
      busy = null
      if (answer.ok) {
        onDone()
      } else {
        problem = Strings.why(answer.why)
      }
    }
  }

  val computers = snapshot?.computers
  ScalingLazyColumn(modifier = Modifier.fillMaxSize(), state = rememberScalingLazyListState()) {
    item(key = "title") { ListHeader { Text(Strings.COMPUTERS) } }
    problem?.let { line ->
      item(key = "problem") { Text(line, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.error), textAlign = TextAlign.Center) }
    }
    if (computers != null) {
      items(computers, key = { it.label }) { computer ->
        val picked = computer.label == snapshot?.label
        FilledTonalButton(
          onClick = { pick(computer) },
          enabled = busy == null,
          modifier = Modifier.fillMaxWidth().semantics { stateDescription = describe(computer, picked) },
        ) {
          Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OnlineMark(computer.online)
            Text(
              computer.name,
              modifier = Modifier.weight(1f),
              color = colorResource(if (computer.online) R.color.text else R.color.text_subtle),
              maxLines = 1,
              overflow = TextOverflow.Ellipsis,
            )
            if (busy == computer.label) {
              CircularProgressIndicator(Modifier.size(18.dp))
            } else if (picked) {
              // The row's state says it for TalkBack.
              Icon(painterResource(R.drawable.tick), contentDescription = null, tint = colorResource(R.color.accent), modifier = Modifier.size(18.dp))
            }
          }
        }
      }
    } else if (problem == null) {
      item(key = "loading") { CircularProgressIndicator() }
    }
  }
}

/** A filled green dot when the computer is online, an empty ring when not. */
@Composable
private fun OnlineMark(online: Boolean) {
  val color = colorResource(if (online) R.color.success else R.color.text_faint)
  Box(
    Modifier.size(8.dp)
      .clearAndSetSemantics {}
      .border(1.5.dp, color, CircleShape)
      .background(if (online) color else Color.Transparent, CircleShape),
  )
}
