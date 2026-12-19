package com.arakun.widgets

import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition

/**
 * Keeps the list the home screen widget draws in the app's own storage, and
 * redraws it (modules/widgets/index.ts). It moves one string: what the list
 * says is JavaScript's (src/widgets).
 */
class ArakunWidgetsModule : Module() {
  private val context get() = requireNotNull(appContext.reactContext)

  override fun definition() = ModuleDefinition {
    Name("ArakunWidgets")

    Function("set") { json: String -> SessionsWidget.keep(context, json) }

    Function("get") { SessionsWidget.kept(context) }
  }
}
