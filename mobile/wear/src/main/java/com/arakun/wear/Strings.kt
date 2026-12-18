package com.arakun.wear

// Every word the Wear OS app shows, in one place so it can be translated
// later. The same words as the phone app (src/lib/format.ts and the session
// screen) and the Apple Watch app (targets/watch/Strings.swift).
object Strings {
  const val SESSIONS = "Sessions"
  const val NO_SESSIONS = "No sessions yet"
  const val SIGN_IN = "Sign in on your phone"
  const val SIGN_IN_HINT = "Open Arakun on your phone and pick a computer."
  const val UPDATE = "Update Arakun on your phone."
  const val OFFLINE = "Offline"
  const val REPLY = "Reply"
  const val STOP = "Stop"
  const val STOP_CONFIRM = "Stop?"
  const val TRY_AGAIN = "Try again"
  const val ON_PHONE = "Answer this on your phone."
  const val THINKING = "Thinking"
  const val UNTITLED = "Untitled session"

  fun status(s: SessionStatus) = when (s) {
    SessionStatus.Working -> "Working"
    SessionStatus.NeedsInput -> "Needs you"
    SessionStatus.Error -> "Failed"
    SessionStatus.Idle -> "Done"
  }

  fun why(why: Why?) = when (why) {
    Why.Gone -> "This session is gone."
    Why.Taken -> "Already answered."
    Why.Update -> UPDATE
    Why.Bad -> "Your phone didn't understand that. Update Arakun."
    Why.Offline, null -> "Couldn't reach your phone."
  }

  /** "Updated 5 min ago", once a snapshot is more than two minutes old. */
  fun updated(minutes: Long) = if (minutes < 60) "Updated $minutes min ago" else "Updated ${minutes / 60} h ago"

  /** The Tile's line, as the phone's list says it. */
  fun waiting(count: Int) = when (count) {
    0 -> "Nothing needs you"
    1 -> "1 session needs you"
    else -> "$count sessions need you"
  }
}
