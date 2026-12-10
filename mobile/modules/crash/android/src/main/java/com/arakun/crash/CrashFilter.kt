package com.arakun.crash

import com.posthog.PostHogEvent

/**
 * What of a crash report leaves the phone, for the ones the native SDK sends
 * itself (a native crash, found at the next launch): JavaScript's
 * `before_send` never sees those. The same fields and rules as `clean` in
 * src/telemetry/crashReports.ts; change both together.
 */
object CrashFilter {
  private val kept = setOf(
    "\$exception_list", "\$exception_level", "\$exception_source", "\$exception_fingerprint",
    "\$debug_images",
    "\$lib", "\$lib_version",
    "\$app_name", "\$app_version", "\$app_build",
    "\$os_name", "\$os_version",
    "\$device_type", "\$device_model", "\$device_manufacturer",
    "\$process_person_profile", "\$geoip_disable",
  )
  private val keptInException = setOf("type", "value", "module", "mechanism", "stacktrace", "thread_id")
  private const val MOST_MESSAGE = 300

  // In this order: a link holds paths and tokens of its own.
  private val rules = listOf(
    Regex("""[A-Za-z][A-Za-z0-9+.-]*://[^\s"'<>]+""") to "<url>",
    Regex("""[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)+""") to "<email>",
    Regex("""(~|\.{1,2})?/[^\s:"'<>]+""") to "<path>",
    Regex("""[A-Za-z0-9_+=-]{24,}""") to "<secret>",
  )

  fun scrub(message: String): String {
    val s = rules.fold(message) { m, (re, mark) -> re.replace(m, mark) }
    return if (s.length > MOST_MESSAGE) s.take(MOST_MESSAGE) + "…" else s
  }

  /** Only crashes go, cut down to the kept fields. */
  fun onlyCrashes(event: PostHogEvent): PostHogEvent? {
    if (event.event != "\$exception") return null
    val props = event.properties ?: return event
    props.keys.retainAll(kept)
    val list = props["\$exception_list"] as? List<*> ?: return event
    props["\$exception_list"] = list.map { item ->
      val entry = item as? Map<*, *> ?: return@map item
      entry.filterKeys { it in keptInException }.mapKeys { it.key.toString() }.mapValues { (k, v) ->
        if (k == "value" && v is String) scrub(v) else v
      }
    }
    return event
  }
}
