package com.arakun.wear

import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** mobile/test/watch, which src/watch/format.test.ts and the Apple Watch app's tests read too. */
private fun fixture(name: String) = File(System.getProperty("fixtures"), name).readText()

private inline fun <reified T> value(d: Decoded<T>): T = (d as? Decoded.Value<T>)?.value ?: throw AssertionError("not read: $d")

class FormatTest {
  @Test fun readsTheSnapshot() {
    val s = value(readSnapshot(fixture("snapshot.json")))
    assertEquals("studio", s.computer)
    assertTrue(s.online)
    assertEquals(listOf("s2", "s4", "s1", "s3"), s.sessions.map { it.id })
    assertEquals(SessionStatus.NeedsInput, s.sessions[0].status)
    assertEquals("Run: npm test", s.sessions[0].asks)
    assertNull(s.sessions[3].project)
    assertEquals(2, s.waiting)
  }

  @Test fun readsTheSignedOutSnapshot() {
    val s = value(readSnapshot(fixture("signed-out.json")))
    assertNull(s.computer)
    assertEquals(emptyList<WatchRow>(), s.sessions)
  }

  @Test fun readsTheSession() {
    val s = value(readSession(fixture("session.json")))
    assertEquals(listOf(EntryKind.User, EntryKind.Agent, EntryKind.Tool), s.entries.map { it.kind })
    assertEquals(listOf(40, 41, 42), s.entries.map { it.n })
    assertEquals(AskKind.Permission, s.ask?.kind)
    assertEquals("t1", s.ask?.call)
    assertEquals(listOf("Allow", "Deny"), s.ask?.options?.map { it.label })
    assertEquals(0, s.queue)
  }

  @Test fun asksForAnUpdateOnAnotherVersion() {
    val json = """{"v":2,"at":1,"computer":"x","online":true,"sessions":[],"more":"new"}"""
    assertEquals(Decoded.Update, readSnapshot(json))
  }

  @Test fun refusesWhatIsNotTheFormat() {
    assertEquals(Decoded.Bad, readSnapshot("{nope"))
    assertEquals(Decoded.Bad, readSnapshot("""{"v":1}"""))
  }

  @Test fun readsAStateOrKindFromALaterPhoneAsTheClosest() {
    val json = """{"v":1,"id":"s","title":"t","status":"paused","entries":[{"n":1,"kind":"diagram","text":"x"}],"ask":{"kind":"vote","text":"?"},"queue":0}"""
    val s = value(readSession(json))
    assertEquals(SessionStatus.Idle, s.status)
    assertEquals(EntryKind.Notice, s.entries[0].kind)
    assertEquals(AskKind.Phone, s.ask?.kind)
  }

  /** Every command the watch sends is one the phone reads (format.ts `readCommand`). */
  @Test fun writesTheCommandsAsTheFixtureHasThem() {
    val want = Json.parseToJsonElement(fixture("commands.json")).jsonArray
    val commands = listOf(
      WatchCommand.List, WatchCommand.Open("s1"), WatchCommand.Close("s1"), WatchCommand.Send("s1", "Now run the linter too"),
      WatchCommand.Answer("s1", "t1", "yes"), WatchCommand.AnswerWords("s1", "q2", "Use the staging database"), WatchCommand.Stop("s1"),
    )
    commands.forEachIndexed { i, c -> assertEquals(want[i], Json.parseToJsonElement(c.json())) }
    // The last one carries `rid`, which is how a reply finds its command on Android.
    assertEquals(want[7], Json.parseToJsonElement(WatchCommand.Open("s1").json(rid = "r7")))
  }

  @Test fun readsEveryReply() {
    val replies = (Json.parseToJsonElement(fixture("replies.json")) as JsonArray).map { readReply((it as JsonObject).toString()) }
    assertEquals(listOf(true, false, false, false, false, false, true), replies.map { it.ok })
    assertEquals(listOf(null, Why.Offline, Why.Gone, Why.Taken, Why.Update, Why.Bad, null), replies.map { it.why })
    assertEquals("r7", replies.last().rid)
  }

  @Test fun takesAReplyThatIsNoneAsOffline() {
    assertEquals(WatchReply(ok = false, why = Why.Offline), readReply("?"))
  }
}
