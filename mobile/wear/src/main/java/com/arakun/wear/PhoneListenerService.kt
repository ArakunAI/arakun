package com.arakun.wear

import com.google.android.gms.wearable.DataEvent
import com.google.android.gms.wearable.DataEventBuffer
import com.google.android.gms.wearable.DataMapItem
import com.google.android.gms.wearable.MessageEvent
import com.google.android.gms.wearable.WearableListenerService

/** Hears the phone, also with the app closed: new data items, and replies to commands. */
class PhoneListenerService : WearableListenerService() {
  override fun onDataChanged(events: DataEventBuffer) {
    val phone = Phone.get(this)
    for (event in events) {
      if (event.type != DataEvent.TYPE_CHANGED) continue
      val path = event.dataItem.uri.path ?: continue
      val text = DataMapItem.fromDataItem(event.dataItem).dataMap.getString("json") ?: continue
      phone.took(path, text)
    }
  }

  override fun onMessageReceived(event: MessageEvent) {
    if (event.path == Phone.REPLY) Phone.get(this).replied(String(event.data, Charsets.UTF_8))
  }
}
