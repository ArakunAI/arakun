package com.arakun.wear

// What the phone sends the watch and what the watch sends back: the format
// src/watch/format.ts writes and reads. Change the two, and test/watch,
// together; FormatTest reads the same fixtures as format.test.ts.

import kotlinx.serialization.KSerializer
import kotlinx.serialization.Serializable
import kotlinx.serialization.descriptors.PrimitiveKind
import kotlinx.serialization.descriptors.PrimitiveSerialDescriptor
import kotlinx.serialization.encoding.Decoder
import kotlinx.serialization.encoding.Encoder
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put

/** The format's version (`WATCH_V`). A message of another version asks for an update. */
const val WATCH_VERSION = 1

internal val json = Json {
  ignoreUnknownKeys = true
  explicitNulls = false
}

/** An enum read by its wire name, a name from a later phone read as `fallback`. */
abstract class Lenient<T : Enum<T>>(name: String, private val all: Array<T>, private val fallback: T, private val wire: (T) -> String) : KSerializer<T> {
  override val descriptor = PrimitiveSerialDescriptor(name, PrimitiveKind.STRING)
  override fun serialize(encoder: Encoder, value: T) = encoder.encodeString(wire(value))
  override fun deserialize(decoder: Decoder): T = decoder.decodeString().let { s -> all.firstOrNull { wire(it) == s } ?: fallback }
}

/** A state from a later phone shows as done, the quietest. */
@Serializable(with = SessionStatus.Wire::class)
enum class SessionStatus(val wire: String) {
  Working("working"), NeedsInput("needs_input"), Error("error"), Idle("idle");

  /** Waits on the person: a question, a permission or a failed run. */
  val needsYou get() = this == NeedsInput || this == Error

  object Wire : Lenient<SessionStatus>("SessionStatus", SessionStatus.entries.toTypedArray(), Idle, { it.wire })
}

/** A kind from a later phone shows as a muted line. */
@Serializable(with = EntryKind.Wire::class)
enum class EntryKind(val wire: String) {
  User("user"), Agent("agent"), Tool("tool"), Thought("thought"), Notice("notice");

  object Wire : Lenient<EntryKind>("EntryKind", EntryKind.entries.toTypedArray(), Notice, { it.wire })
}

/** `Permission` and `Question` have buttons; `Reply` takes words; `Phone` is answered on the phone only. */
@Serializable(with = AskKind.Wire::class)
enum class AskKind(val wire: String) {
  Permission("permission"), Question("question"), Reply("reply"), Phone("phone");

  object Wire : Lenient<AskKind>("AskKind", AskKind.entries.toTypedArray(), Phone, { it.wire })
}

@Serializable(with = Why.Wire::class)
enum class Why(val wire: String) {
  Offline("offline"), Gone("gone"), Taken("taken"), Update("update"), Bad("bad");

  object Wire : Lenient<Why>("Why", Why.entries.toTypedArray(), Bad, { it.wire })
}

@Serializable
data class WatchRow(
  val id: String,
  val title: String,
  val project: String? = null,
  val status: SessionStatus,
  val updated: Long? = null,
  val asks: String? = null,
)

@Serializable
data class WatchSnapshot(
  val v: Int,
  /** Unix seconds when the phone wrote it. */
  val at: Long,
  /** Null once the phone signed out: the watch forgets everything. */
  val computer: String?,
  val online: Boolean,
  val sessions: List<WatchRow>,
) {
  /** How many sessions wait on the person, which the Tile shows. */
  val waiting get() = sessions.count { it.status.needsYou }
}

@Serializable
data class WatchEntry(val n: Int, val kind: EntryKind, val text: String)

@Serializable
data class WatchOption(val id: String, val label: String)

@Serializable
data class WatchAsk(val kind: AskKind, val call: String? = null, val text: String, val options: List<WatchOption>? = null)

@Serializable
data class WatchSession(
  val v: Int,
  val id: String,
  val title: String,
  val status: SessionStatus,
  val entries: List<WatchEntry>,
  val ask: WatchAsk? = null,
  /** Prompts waiting for the turn to end. */
  val queue: Int,
)

/** A message read: its value, a version this watch doesn't know, or not the format at all. */
sealed interface Decoded<out T> {
  data class Value<T>(val value: T) : Decoded<T>
  data object Update : Decoded<Nothing>
  data object Bad : Decoded<Nothing>
}

private inline fun <reified T> read(text: String): Decoded<T> {
  // The version first, so a later phone's new fields ask for an update instead of failing.
  val v = runCatching { json.parseToJsonElement(text).jsonObject["v"]?.jsonPrimitive?.intOrNull }.getOrNull() ?: return Decoded.Bad
  if (v != WATCH_VERSION) return Decoded.Update
  return runCatching { json.decodeFromString<T>(text) }.fold({ Decoded.Value(it) }, { Decoded.Bad })
}

fun readSnapshot(text: String): Decoded<WatchSnapshot> = read(text)

fun readSession(text: String): Decoded<WatchSession> = read(text)

sealed interface WatchCommand {
  data object List : WatchCommand
  data class Open(val id: String) : WatchCommand
  data class Close(val id: String) : WatchCommand
  data class Send(val id: String, val text: String) : WatchCommand
  data class Answer(val id: String, val call: String, val option: String) : WatchCommand
  data class AnswerWords(val id: String, val call: String, val text: String) : WatchCommand
  data class Stop(val id: String) : WatchCommand

  /** The command as the phone reads it; `rid` names it, so its reply can be found. */
  fun json(rid: String? = null): String = buildJsonObject {
    put("v", WATCH_VERSION)
    when (val c = this@WatchCommand) {
      List -> put("do", "list")
      is Open -> { put("do", "open"); put("id", c.id) }
      is Close -> { put("do", "close"); put("id", c.id) }
      is Send -> { put("do", "send"); put("id", c.id); put("text", c.text) }
      is Answer -> { put("do", "answer"); put("id", c.id); put("call", c.call); put("option", c.option) }
      is AnswerWords -> { put("do", "answer"); put("id", c.id); put("call", c.call); put("text", c.text) }
      is Stop -> { put("do", "stop"); put("id", c.id) }
    }
    if (rid != null) put("rid", rid)
  }.toString()
}

@Serializable
data class WatchReply(val ok: Boolean, val why: Why? = null, val rid: String? = null)

/** The phone's answer; one that can't be read counts as not reaching it. */
fun readReply(text: String): WatchReply = runCatching { json.decodeFromString<WatchReply>(text) }.getOrElse { WatchReply(ok = false, why = Why.Offline) }
