package com.arakun.testlab

import android.provider.Settings
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition

/**
 * Tells one of Google's test devices apart (modules/testlab/index.ts). The
 * setting is the one Firebase Test Lab documents:
 * https://firebase.google.com/docs/test-lab/android/android-studio
 */
class ArakunTestLabModule : Module() {
  private val context get() = requireNotNull(appContext.reactContext)

  override fun definition() = ModuleDefinition {
    Name("ArakunTestLab")

    Function("onTestDevice") {
      Settings.System.getString(context.contentResolver, "firebase.test.lab") == "true"
    }
  }
}
