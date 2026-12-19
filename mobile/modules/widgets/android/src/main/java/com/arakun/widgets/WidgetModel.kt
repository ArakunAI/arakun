package com.arakun.widgets

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull

// What the home screen widget says of the list the app kept: the Kotlin of
// targets/watch/WidgetModel.swift, which the iPhone's and the Apple Watch's
// widgets draw. Change the two together; WidgetModelTest reads the same
// fixtures in test/watch.

/** The watch format's version (src/watch/format.ts `WATCH_V`). */
const val WATCH_V = 1

/** A session's state; one from a later phone reads as done, the quietest. */
enum class Status(val wire: String) {
  Working("working"), NeedsInput("needs_input"), Error("error"), Idle("idle");

  /** Waits on the person: a question, a permission or a failed run. */
  val needsYou get() = this == NeedsInput || this == Error

  companion object {
    fun of(wire: String?) = entries.firstOrNull { it.wire == wire } ?: Idle
  }
}

/** The part of a list's row the widget draws. */
data class Row(val id: String, val title: String, val status: Status, val asks: String? = null)

/** The list as the app keeps it; `computer` is null once the phone signed out. */
data class Snapshot(val at: Long, val computer: String?, val sessions: List<Row>)

/** `json`, the watch format's snapshot; null for anything else, another version included. */
fun readSnapshot(json: String?): Snapshot? {
  if (json == null) return null
  return runCatching {
    val o = Json.parseToJsonElement(json).jsonObject
    if (o.int("v") != WATCH_V) return null
    Snapshot(
      at = o["at"]?.jsonPrimitive?.longOrNull ?: 0,
      computer = o.text("computer"),
      sessions = o["sessions"]?.jsonArray.orEmpty().map { e ->
        val r = e.jsonObject
        Row(id = r.text("id")!!, title = r.text("title").orEmpty(), status = Status.of(r.text("status")), asks = r.text("asks"))
      },
    )
  }.getOrNull()
}

private fun JsonObject.text(key: String) = this[key]?.jsonPrimitive?.contentOrNull

private fun JsonObject.int(key: String) = this[key]?.jsonPrimitive?.intOrNull

class WidgetModel(snapshot: Snapshot?) {
  /** Read from the JSON the app kept; anything else reads as signed out. */
  constructor(json: String?) : this(readSnapshot(json))

  /** Null while the phone is signed out. */
  val computer: String? = snapshot?.computer

  /** The rows a list widget shows: what waits, then what runs, then the rest, as the phone ordered them. */
  val rows: List<Row> = if (computer == null) emptyList() else snapshot?.sessions.orEmpty()

  /** How many sessions wait on the person. */
  val waiting: Int = rows.count { it.status.needsYou }
  val working: Int = rows.count { it.status == Status.Working }

  /** The first session that waits, which the widget names and opens. */
  val first: Row? = rows.firstOrNull { it.status.needsYou }

  /** Unix seconds when the phone wrote the list. */
  val at: Long = snapshot?.at ?: 0

  val signedOut: Boolean get() = computer == null

  /** "2 need you", or "Nothing needs you". */
  val headline: String
    get() = when {
      signedOut -> WidgetWords.SIGN_IN
      waiting == 0 -> WidgetWords.NOTHING
      else -> WidgetWords.needYou(waiting)
    }

  /** The first line of a card: the session that waits, or that nothing does. */
  val title: String
    get() = when {
      signedOut -> WidgetWords.SIGN_IN
      first == null -> WidgetWords.NOTHING
      else -> first.title.ifEmpty { WidgetWords.UNTITLED }
    }

  /** Under it: what that session asks, or how many run. Null when there is nothing to add. */
  val detail: String?
    get() = when {
      signedOut -> null
      first != null -> first.asks ?: WidgetWords.NEEDS_YOU
      working > 0 -> WidgetWords.working(working)
      else -> null
    }

  /** How many more wait behind the first, for a card with one more line. */
  val more: String? get() = if (waiting > 1) WidgetWords.more(waiting - 1) else null

  /** One line for a place with room for nothing else. */
  val inline: String
    get() = when {
      signedOut -> WidgetWords.SIGN_IN
      waiting == 0 -> if (working > 0) WidgetWords.working(working) else WidgetWords.NOTHING
      waiting == 1 -> WidgetWords.ONE_SESSION
      else -> WidgetWords.sessions(waiting)
    }

  /** The number a small shape shows: what waits, or what runs when nothing does. */
  val count: Int get() = if (waiting > 0) waiting else working

  /** The words under that number. */
  val countLabel: String
    get() = when {
      waiting == 1 -> WidgetWords.ONE_WAITING_LABEL
      waiting == 0 && working > 0 -> WidgetWords.WORKING_LABEL
      else -> WidgetWords.WAITING_LABEL
    }

  /** The home screen widget's header: "Arakun · 2 need you", or the app's name alone. */
  val header: String get() = if (!signedOut && waiting > 0) "${WidgetWords.APP} · $headline" else WidgetWords.APP

  /** What a tap opens: the session that waits, or the app. */
  val url: String get() = first?.let { url(it.id) } ?: HOME

  /** What the widgets are redrawn for: a change in this, not in the list's time. */
  val key: String get() = listOf(waiting.toString(), working.toString(), first?.id.orEmpty(), first?.asks.orEmpty(), computer.orEmpty()).joinToString("\u001f")

  companion object {
    const val HOME = "arakun://"

    private const val SESSION = "arakun://s/"

    /** `arakun://s/<id>`, which the app's router opens as its session route. */
    fun url(session: String) = SESSION + encode(session)

    /** The session a widget's link names; null for any other link. */
    fun session(url: String): String? {
      if (!url.startsWith(SESSION)) return null
      val id = url.removePrefix(SESSION)
      if (id.isEmpty() || id.contains('/')) return null
      return runCatching { java.net.URLDecoder.decode(id.replace("+", "%2B"), "UTF-8") }.getOrNull()
    }

    /** Percent-encodes all but the characters a path takes as they are. */
    private fun encode(s: String) = s.toByteArray(Charsets.UTF_8).joinToString("") { b ->
      val c = b.toInt().toChar()
      if (b >= 0 && (c.isLetterOrDigit() || c in "-._~")) c.toString() else "%%%02X".format(b.toInt() and 0xFF)
    }
  }
}

/** How a row's note is colored. */
enum class Tone { Asks, Failed, Working }

data class Note(val text: String, val tone: Tone)

/** What a list widget says beside a row's title: what it asks, that it failed or that it runs. A done session has none. */
fun note(row: Row): Note? = when (row.status) {
  Status.NeedsInput -> Note(row.asks ?: WidgetWords.NEEDS_YOU, Tone.Asks)
  Status.Error -> Note(WidgetWords.FAILED, Tone.Failed)
  Status.Working -> Note(WidgetWords.WORKING_WORD, Tone.Working)
  Status.Idle -> null
}

/** The most rows the home screen widget shows. */
const val MOST_ROWS = 5

/** How many rows fit a widget `heightDp` tall: the header, then one row every 34 dp. */
fun rowsFor(heightDp: Int): Int = ((heightDp - 30) / 34).coerceIn(1, MOST_ROWS)

/** The widgets' words, as targets/watch/WidgetModel.swift and the phone's list say them (src/lib/format.ts). */
object WidgetWords {
  const val APP = "Arakun"
  const val NOTHING = "Nothing needs you"
  const val NEEDS_YOU = "Needs you"
  const val SIGN_IN = "Sign in on your phone"
  const val UNTITLED = "Untitled session"
  const val ONE_SESSION = "1 session needs you"
  const val WAITING_LABEL = "need you"
  const val ONE_WAITING_LABEL = "needs you"
  const val WORKING_LABEL = "working"
  const val WORKING_WORD = "Working"
  const val FAILED = "Failed"

  /** On the phone, where the widget is on the phone itself. */
  const val SIGN_IN_HERE = "Open Arakun to sign in"

  fun needYou(count: Int) = if (count == 1) "1 needs you" else "$count need you"
  fun sessions(count: Int) = "$count sessions need you"
  fun working(count: Int) = "$count working"
  fun more(count: Int) = if (count == 1) "+1 more needs you" else "+$count more need you"
}
