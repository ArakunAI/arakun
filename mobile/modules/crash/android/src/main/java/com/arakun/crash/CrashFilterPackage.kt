package com.arakun.crash

import android.app.Application
import android.content.Context
import com.posthogreactnativeplugin.PosthogReactNativePlugin
import expo.modules.core.interfaces.ApplicationLifecycleListener
import expo.modules.core.interfaces.Package

/** Adds the filter in Application.onCreate, before the JS bundle loads, so it also sees the crash from the last launch. */
class CrashFilterPackage : Package {
  override fun createApplicationLifecycleListeners(context: Context): List<ApplicationLifecycleListener> =
    listOf(object : ApplicationLifecycleListener {
      override fun onCreate(application: Application) {
        PosthogReactNativePlugin.addBeforeSend { CrashFilter.onlyCrashes(it) }
      }
    })
}
