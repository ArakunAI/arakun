package com.arakun.wear

import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.colorResource
import androidx.wear.compose.foundation.lazy.ScalingLazyColumn
import androidx.wear.compose.foundation.lazy.items
import androidx.wear.compose.foundation.lazy.rememberScalingLazyListState
import androidx.wear.compose.material3.Button
import androidx.wear.compose.material3.FilledTonalButton
import androidx.wear.compose.material3.ListHeader
import androidx.wear.compose.material3.MaterialTheme
import androidx.wear.compose.material3.Text

/**
 * What to say to a session: dictated, or one of the answers that come up
 * most, sent with one tap. `asks` is the question the words answer, when the
 * session asked one that takes words.
 */
@Composable
fun ReplyScreen(asks: String?, onDictate: () -> Unit, onWords: (String) -> Unit) {
  ScalingLazyColumn(modifier = Modifier.fillMaxSize(), state = rememberScalingLazyListState()) {
    item(key = "title") { ListHeader { Text(Strings.REPLY) } }
    if (asks != null) {
      item(key = "asks") { Text(asks, style = MaterialTheme.typography.bodySmall, color = colorResource(R.color.text_subtle), modifier = Modifier.fillMaxWidth()) }
    }
    // The system's input: voice first, then the keyboard.
    item(key = "dictate") { Button(onClick = onDictate, modifier = Modifier.fillMaxWidth()) { Text(Strings.DICTATE) } }
    items(Strings.QUICK_REPLIES, key = { it }) { words ->
      FilledTonalButton(onClick = { onWords(words) }, modifier = Modifier.fillMaxWidth()) { Text(words) }
    }
  }
}
