package com.arakun.watch

import android.content.Intent
import com.facebook.react.HeadlessJsTaskService
import com.google.android.gms.wearable.MessageEvent
import com.google.android.gms.wearable.WearableListenerService

/** Hears a command from the Wear OS app and runs it in JavaScript (WatchTaskService). */
class WatchListenerService : WearableListenerService() {
  override fun onMessageReceived(event: MessageEvent) {
    if (event.path != WatchInbox.COMMAND) return
    val id = WatchInbox.receive(event.sourceNodeId)
    val json = String(event.data, Charsets.UTF_8)
    val intent = Intent(applicationContext, WatchTaskService::class.java).putExtra("id", id).putExtra("json", json)
    try {
      HeadlessJsTaskService.acquireWakeLockNow(applicationContext)
      applicationContext.startService(intent)
    } catch (e: IllegalStateException) {
      // Android would not start the service from the background.
      WatchInbox.reply(applicationContext, id, """{"ok":false,"why":"offline"}""")
    }
  }
}
