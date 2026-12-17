package com.arakun.watch

import android.content.Intent
import com.facebook.react.HeadlessJsTaskService
import com.facebook.react.bridge.Arguments
import com.facebook.react.jstasks.HeadlessJsTaskConfig

/** Runs one command in the `ArakunWatch` task (src/watch/start.ts), with the app open or not. */
class WatchTaskService : HeadlessJsTaskService() {
  override fun getTaskConfig(intent: Intent?): HeadlessJsTaskConfig? {
    val extras = intent?.extras ?: return null
    // Inside the 25 s the watch waits.
    return HeadlessJsTaskConfig("ArakunWatch", Arguments.fromBundle(extras), 25_000, true)
  }
}
