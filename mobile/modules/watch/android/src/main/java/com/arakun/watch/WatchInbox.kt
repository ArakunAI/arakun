package com.arakun.watch

import android.content.Context
import com.google.android.gms.wearable.PutDataMapRequest
import com.google.android.gms.wearable.Wearable
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap

/**
 * The phone's end of the Data Layer. A command keeps the watch it came from
 * until JavaScript answers it; what the phone posts goes in a data item the
 * watch reads, the latest of each kind.
 */
object WatchInbox {
  const val COMMAND = "/arakun/cmd"
  const val REPLY = "/arakun/reply"

  private val from = ConcurrentHashMap<String, String>()

  /** Keeps the watch `node` that sent a command, under a new id. */
  fun receive(node: String): String = UUID.randomUUID().toString().also { from[it] = node }

  fun reply(context: Context, id: String, json: String) {
    val node = from.remove(id) ?: return
    Wearable.getMessageClient(context).sendMessage(node, REPLY, json.toByteArray(Charsets.UTF_8))
  }

  fun post(context: Context, kind: String, json: String) {
    val request = PutDataMapRequest.create("/arakun/$kind").apply {
      dataMap.putString("json", json)
      // The same JSON twice is no change to the Data Layer: the time makes it one.
      dataMap.putLong("at", System.currentTimeMillis())
    }
    Wearable.getDataClient(context).putDataItem(request.asPutDataRequest().setUrgent())
  }
}
