package com.arakun.wear

// Every word the Wear OS app shows, in one place so it can be translated
// later. The same words as the phone app (src/lib/format.ts and the session
// screen) and the Apple Watch app (targets/watch/Strings.swift).
object Strings {
  const val SESSIONS = "Sessions"
  const val NO_SESSIONS = "No sessions yet"
  const val NO_SESSIONS_HINT = "Start one here or on your computer."
  const val NEEDS_YOU = "Needs you"
  const val WORKING = "Working"
  const val DONE = "Done"
  const val NEW_SESSION = "New session"
  const val COMPUTERS = "Computers"
  const val WHERE_TO_START = "Where"
  const val PROMPT = "What should it do?"
  const val STARTING = "Starting"
  const val NO_PLACES = "Open a project in Arakun on your computer first."
  const val ALLOW = "Allow"
  const val DENY = "Deny"
  const val DICTATE = "Dictate"
  val QUICK_REPLIES = listOf("Continue", "Yes", "No", "Run the tests")
  const val NOW = "now"
  const val PICKED = "Picked"
  const val ONLINE = "Online"
  const val SIGN_IN = "Sign in on your phone"
  const val SIGN_IN_HINT = "Open Arakun on your phone and pick a computer."
  const val UPDATE = "Update Arakun on your phone."
  const val OFFLINE = "Offline"
  const val REPLY = "Reply"
  const val STOP = "Stop"
  const val STOP_TITLE = "Stop this turn?"
  const val CANCEL = "Cancel"
  const val SENT = "Sent"
  const val TRY_AGAIN = "Try again"
  const val ON_PHONE = "Answer this on your phone."
  const val THINKING = "Thinking"
  const val UNTITLED = "Untitled session"
  const val OPEN = "Open"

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

  fun minutes(n: Long) = "$n min"
  fun hours(n: Long) = "$n h"
  fun days(n: Long) = "$n d"

  /** A group's heading, with its count when it is the one that waits. */
  fun needsYou(count: Int) = "$NEEDS_YOU · $count"

  fun computerOffline(name: String) = if (name.isEmpty()) OFFLINE else "$name is offline"
  const val COMPUTER_OFFLINE_HINT = "Arakun must be running on it."

  fun queued(count: Int) = if (count == 1) "1 prompt waits for its turn" else "$count prompts wait for their turn"

  /** "Updated 5 min ago", once a snapshot is more than two minutes old. */
  fun updated(minutes: Long) = if (minutes < 60) "Updated $minutes min ago" else "Updated ${minutes / 60} h ago"

  /** The Tile's line, as the phone's list says it. */
  fun waiting(count: Int) = when (count) {
    0 -> "Nothing needs you"
    1 -> "1 session needs you"
    else -> "$count sessions need you"
  }

  /** Under "Nothing needs you" on the Tile. */
  fun working(count: Int) = if (count == 1) "1 session working" else "$count sessions working"
}
