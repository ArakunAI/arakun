package com.arakun.wear

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.res.colorResource
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import androidx.wear.compose.material3.MaterialTheme
import androidx.wear.compose.navigation.SwipeDismissableNavHost
import androidx.wear.compose.navigation.composable
import androidx.wear.compose.navigation.rememberSwipeDismissableNavController
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow

class MainActivity : ComponentActivity() {
  /** The session the Tile asked to open, until the app has opened it. */
  private val opening = MutableStateFlow<String?>(null)

  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    // A recreated activity has its screens back already.
    if (savedInstanceState == null) opening.value = intent?.getStringExtra(EXTRA_SESSION)
    val phone = Phone.get(this)
    setContent { Theme { App(phone, opening) } }
  }

  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    intent.getStringExtra(EXTRA_SESSION)?.let { opening.value = it }
  }

  companion object {
    /** The extra the Tile's Open sets: the id of the session to open. */
    const val EXTRA_SESSION = "session"
  }
}

/** How often the watch asks again while on screen, which keeps the phone's link to the computer up (src/watch/bridge.ts `IDLE_MS`). */
private const val ASK_EVERY_MS = 30_000L

@Composable
private fun App(phone: Phone, opening: MutableStateFlow<String?>) {
  val nav = rememberSwipeDismissableNavController()
  val lifecycle = LocalLifecycleOwner.current.lifecycle
  val open by opening.collectAsState()
  LaunchedEffect(Unit) {
    phone.catchUp()
    lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
      while (true) {
        phone.send(WatchCommand.List)
        delay(ASK_EVERY_MS)
      }
    }
  }
  LaunchedEffect(open) {
    val id = open ?: return@LaunchedEffect
    opening.value = null
    nav.navigate("session/$id") { popUpTo("sessions") }
  }
  SwipeDismissableNavHost(navController = nav, startDestination = "sessions") {
    composable("sessions") {
      SessionsScreen(
        phone,
        onOpen = { nav.navigate("session/$it") },
        onNew = { nav.navigate("new") },
        onComputers = { nav.navigate("computers") },
      )
    }
    composable("session/{id}") { entry ->
      val id = entry.arguments?.getString("id") ?: return@composable
      val snapshot by phone.snapshot.collectAsState()
      val title = snapshot?.sessions?.firstOrNull { it.id == id }?.title.orEmpty()
      SessionScreen(phone, id = id, title = title)
    }
    composable("new") {
      // The new session takes the place of this screen: back goes to the list.
      NewSessionScreen(phone, onStarted = { id -> nav.navigate("session/$id") { popUpTo("sessions") } })
    }
    composable("computers") {
      ComputersScreen(phone, onDone = { nav.popBackStack() })
    }
  }
}

/** design/tokens.json's dark colors (res/values/tokens.xml) over the system's watch theme. */
@Composable
private fun Theme(content: @Composable () -> Unit) {
  val colors = MaterialTheme.colorScheme.copy(
    primary = colorResource(R.color.accent),
    onPrimary = colorResource(R.color.on_accent),
    background = colorResource(R.color.background),
    onBackground = colorResource(R.color.text),
    error = colorResource(R.color.error),
  )
  MaterialTheme(colorScheme = colors, content = content)
}
