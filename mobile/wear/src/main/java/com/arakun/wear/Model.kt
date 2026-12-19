package com.arakun.wear

// What the watch's screens and its Tile say, worked out apart from them so a
// JVM test can check it (ModelTest). The composables only lay this out. The
// same as the Apple Watch app's targets/watch/Model.swift.

/** The list as the phone groups it (src/lib/sessions.ts `inboxGroups`). */
data class Groups(
  val needs: List<WatchRow> = emptyList(),
  val working: List<WatchRow> = emptyList(),
  val done: List<WatchRow> = emptyList(),
) {
  val isEmpty get() = needs.isEmpty() && working.isEmpty() && done.isEmpty()
}

/** The phone already ordered the rows; this only splits them. */
fun groups(rows: List<WatchRow>): Groups {
  val (needs, rest) = rows.partition { it.status.needsYou }
  val (working, done) = rest.partition { it.status == SessionStatus.Working }
  return Groups(needs, working, done)
}

/** The line under a row's title. */
sealed interface RowLine {
  val text: String

  /** What it asks of you. */
  data class Asks(override val text: String) : RowLine

  /** Why it stopped. */
  data class Failed(override val text: String) : RowLine

  /** Its project and how long ago it changed. */
  data class Quiet(override val text: String) : RowLine
}

fun line(row: WatchRow, now: Long): RowLine? = when (row.status) {
  SessionStatus.NeedsInput -> RowLine.Asks(row.asks ?: Strings.status(SessionStatus.NeedsInput))
  SessionStatus.Error -> RowLine.Failed(row.asks ?: Strings.status(SessionStatus.Error))
  SessionStatus.Working, SessionStatus.Idle -> {
    val parts = listOfNotNull(row.project, row.updated?.let { age(now - it) })
    if (parts.isEmpty()) null else RowLine.Quiet(parts.joinToString(" · "))
  }
}

/** How long ago, short enough for a row: "now", "5 min", "3 h", "2 d". */
fun age(seconds: Long): String = when {
  seconds < 60 -> Strings.NOW
  seconds < 3600 -> Strings.minutes(seconds / 60)
  seconds < 86_400 -> Strings.hours(seconds / 3600)
  else -> Strings.days(seconds / 86_400)
}

/** A place as the phone's list names it (src/lib/places.ts `placeLabel`). */
fun title(place: WatchPlace): String = place.env?.let { "${place.project} · $it" } ?: place.project

/** The filled button: what lets a permission go ahead once. A question has none. */
fun mainOption(ask: WatchAsk): WatchOption? =
  if (ask.kind == AskKind.Permission) ask.options?.firstOrNull { it.allows } else null

/** The command that sends `words` to a session: the answer to a question that takes words, a prompt otherwise. */
fun reply(words: String, session: WatchSession): WatchCommand? {
  val text = words.trim()
  if (text.isEmpty()) return null
  val ask = session.ask
  if (ask != null && ask.kind == AskKind.Reply && ask.call != null) return WatchCommand.AnswerWords(session.id, ask.call, text)
  return WatchCommand.Send(session.id, text)
}

/**
 * What the top of the list says when it is not live: the phone out of
 * reach, the computer away, or an old list. Null while it is current.
 */
fun notice(s: WatchSnapshot, reachable: Boolean, now: Long): String? {
  val minutes = (now - s.at) / 60
  val old = if (minutes >= 2) Strings.updated(minutes) else null
  if (!reachable) return listOfNotNull(Strings.why(Why.Offline), old).joinToString(" ")
  if (!s.online) return Strings.computerOffline(s.computer.orEmpty())
  return old
}

/**
 * A list the phone sent for the widgets and the Tile has no places,
 * computers or label: those are the watch app's own (src/watch/format.ts
 * `widgetSnapshot`). It takes them from the list kept, so New session and the
 * computer row do not come and go.
 */
fun keepingExtras(list: WatchSnapshot, old: WatchSnapshot?): WatchSnapshot {
  if (old == null || list.label != null || old.label == null || list.computer != old.computer) return list
  return list.copy(label = old.label, places = list.places ?: old.places, computers = list.computers ?: old.computers)
}

/** Whether a failed command is worth sending again: only when it never arrived. */
fun canRetry(why: Why?): Boolean = why == Why.Offline || why == null

/** What TalkBack says of a computer besides its name. */
fun describe(computer: WatchComputer, picked: Boolean): String =
  listOfNotNull(if (computer.online) Strings.ONLINE else Strings.OFFLINE, if (picked) Strings.PICKED else null).joinToString(", ")

/** What the Tile shows. `open` is the session its Open button starts the app on. */
data class TileView(val headline: String, val title: String? = null, val detail: String? = null, val open: String? = null)

/** The first session that waits and what it asks; with none, how many work. */
fun tile(s: WatchSnapshot?): TileView {
  if (s == null) return TileView(Strings.SIGN_IN)
  val first = s.sessions.firstOrNull { it.status.needsYou }
  if (first == null) {
    val working = s.sessions.count { it.status == SessionStatus.Working }
    return TileView(Strings.waiting(0), detail = if (working > 0) Strings.working(working) else null)
  }
  return TileView(
    headline = Strings.waiting(s.waiting),
    title = first.title.ifEmpty { Strings.UNTITLED },
    detail = first.asks ?: Strings.status(first.status),
    open = first.id,
  )
}
