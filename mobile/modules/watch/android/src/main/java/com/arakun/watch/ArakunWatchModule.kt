package com.arakun.watch

import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition

/** The way back to the Wear OS app (modules/watch/index.ts). Commands come in through WatchTaskService. */
class ArakunWatchModule : Module() {
  private val context get() = requireNotNull(appContext.reactContext)

  override fun definition() = ModuleDefinition {
    Name("ArakunWatch")

    Function("reply") { id: String, json: String -> WatchInbox.reply(context, id, json) }

    Function("post") { kind: String, json: String -> WatchInbox.post(context, kind, json) }
  }
}
