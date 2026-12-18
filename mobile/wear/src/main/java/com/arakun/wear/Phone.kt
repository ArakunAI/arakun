package com.arakun.wear

import android.content.Context
import androidx.wear.tiles.TileService
import com.google.android.gms.wearable.DataMapItem
import com.google.android.gms.wearable.Wearable
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.tasks.await
import kotlinx.coroutines.withTimeoutOrNull

/**
 * The watch's end of the Wearable Data Layer. The phone keeps the snapshot
 * and the open session as data items (modules/watch, WatchInbox.kt); commands
 * go as messages, and each reply comes back as one on /arakun/reply, named
 * by the command's `rid`.
 */
class Phone private constructor(private val context: Context) {
  private val kept = Kept(PrefsStore(context))
  private val replies = ConcurrentHashMap<String, CompletableDeferred<WatchReply>>()
  /** The session on screen: only its updates are shown. */
  @Volatile private var watching: String? = null

  private val _snapshot = MutableStateFlow(kept.snapshot())
  private val _session = MutableStateFlow<WatchSession?>(null)
  private val _needsUpdate = MutableStateFlow(false)
  val snapshot: StateFlow<WatchSnapshot?> = _snapshot
  val session: StateFlow<WatchSession?> = _session
  /** The phone speaks another version of the format. */
  val needsUpdate: StateFlow<Boolean> = _needsUpdate

  /** Sends `command` to the phone and waits for its reply. */
  suspend fun send(command: WatchCommand): WatchReply {
    val offline = WatchReply(ok = false, why = Why.Offline)
    val nodes = runCatching { Wearable.getNodeClient(context).connectedNodes.await() }.getOrNull().orEmpty()
    val phone = nodes.firstOrNull { it.isNearby } ?: nodes.firstOrNull() ?: return offline
    val rid = UUID.randomUUID().toString()
    val reply = CompletableDeferred<WatchReply>()
    replies[rid] = reply
    try {
      Wearable.getMessageClient(context).sendMessage(phone.id, COMMAND, command.json(rid).toByteArray()).await()
      // The phone answers within 25 s (src/watch/bridge.ts and its headless task).
      val got = withTimeoutOrNull(REPLY_WITHIN_MS) { reply.await() } ?: offline
      if (got.why == Why.Update) _needsUpdate.value = true
      return got
    } catch (e: Exception) {
      return offline
    } finally {
      replies.remove(rid)
    }
  }

  fun open(id: String) {
    watching = id
    _session.value = kept.session()?.takeIf { it.id == id }
  }

  fun close() {
    watching = null
    _session.value = null
  }

  /** What the phone kept for the watch while the app was closed. */
  suspend fun catchUp() {
    val items = runCatching { Wearable.getDataClient(context).dataItems.await() }.getOrNull() ?: return
    try {
      for (item in items) {
        val text = DataMapItem.fromDataItem(item).dataMap.getString("json") ?: continue
        took(item.uri.path ?: continue, text)
      }
    } finally {
      items.release()
    }
  }

  /** A data item at `path` (/arakun/snapshot or /arakun/session) holding `text`. */
  fun took(path: String, text: String) {
    when (path) {
      SNAPSHOT -> when (val d = readSnapshot(text)) {
        is Decoded.Value -> {
          val before = kept.waiting
          kept.save(d.value)
          _snapshot.value = d.value.takeIf { it.computer != null }
          if (d.value.computer == null) _session.value = null
          if (kept.waiting != before) TileService.getUpdater(context).requestUpdate(SessionsTileService::class.java)
        }
        Decoded.Update -> _needsUpdate.value = true
        Decoded.Bad -> {}
      }
      SESSION -> when (val d = readSession(text)) {
        is Decoded.Value -> {
          kept.save(d.value)
          if (d.value.id == watching) _session.value = d.value
        }
        Decoded.Update -> _needsUpdate.value = true
        Decoded.Bad -> {}
      }
    }
  }

  fun replied(text: String) {
    val reply = readReply(text)
    reply.rid?.let { replies[it]?.complete(reply) }
  }

  companion object {
    const val COMMAND = "/arakun/cmd"
    const val REPLY = "/arakun/reply"
    const val SNAPSHOT = "/arakun/snapshot"
    const val SESSION = "/arakun/session"
    private const val REPLY_WITHIN_MS = 25_000L

    @Volatile private var one: Phone? = null

    /** One per process: the activity, the listener service and the Tile share it. */
    fun get(context: Context): Phone = one ?: synchronized(this) { one ?: Phone(context.applicationContext).also { one = it } }
  }
}

/** Kept's store on the watch. */
class PrefsStore(context: Context) : Store {
  private val prefs = context.getSharedPreferences("arakun", Context.MODE_PRIVATE)
  override fun get(key: String): String? = prefs.getString(key, null)
  override fun put(key: String, value: String?) {
    prefs.edit().apply { if (value == null) remove(key) else putString(key, value) }.apply()
  }
}
