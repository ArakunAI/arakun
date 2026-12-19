package com.arakun.widgets

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** mobile/test/watch, which src/watch/format.test.ts and the watch apps' tests read too. */
private fun fixture(name: String) = File(System.getProperty("fixtures"), name).readText()

private fun row(id: String, status: Status, asks: String? = null) = Row(id = id, title = id, status = status, asks = asks)

private fun model(rows: List<Row>, at: Long = 1_000) = WidgetModel(Snapshot(at = at, computer = "studio", sessions = rows))

/** The same cases as targets/watch-tests/WidgetModelTests.swift. */
class WidgetModelTest {
  @Test fun namesTheFirstSessionThatWaitsAndWhatItAsks() {
    val m = WidgetModel(fixture("snapshot.json"))
    assertEquals(2, m.waiting)
    assertEquals(1, m.working)
    assertEquals("2 need you", m.headline)
    assertEquals("Arakun · 2 need you", m.header)
    assertEquals("Fix the login redirect", m.title)
    assertEquals("Run: npm test", m.detail)
    assertEquals("+1 more needs you", m.more)
    assertEquals("2 sessions need you", m.inline)
    assertEquals("arakun://s/s2", m.url)
    assertEquals(listOf("s2", "s4", "s1", "s3"), m.rows.map { it.id })
    assertEquals(1_765_900_000L, m.at)
  }

  @Test fun readsTheFullListAsWell() {
    val m = WidgetModel(fixture("snapshot-full.json"))
    assertEquals("studio", m.computer)
  }

  @Test fun saysNothingNeedsYouAndHowManyRun() {
    val m = model(listOf(row("a", Status.Working), row("b", Status.Idle)))
    assertEquals("Nothing needs you", m.headline)
    assertEquals("Arakun", m.header)
    assertEquals("Nothing needs you", m.title)
    assertEquals("1 working", m.detail)
    assertNull(m.more)
    assertEquals("1 working", m.inline)
    assertEquals(WidgetModel.HOME, m.url)
    assertNull(model(emptyList()).detail)
    assertEquals("Nothing needs you", model(emptyList()).inline)
  }

  @Test fun countsOneSessionInTheSingular() {
    val m = model(listOf(row("a", Status.NeedsInput)))
    assertEquals("1 needs you", m.headline)
    assertEquals("1 session needs you", m.inline)
    assertEquals("Needs you", m.detail)
    assertNull(m.more)
  }

  @Test fun showsTheNumberThatWaitsOrElseTheNumberThatRuns() {
    assertEquals(2, model(listOf(row("a", Status.NeedsInput), row("b", Status.Error), row("c", Status.Working))).count)
    assertEquals("need you", model(listOf(row("a", Status.NeedsInput), row("b", Status.Error))).countLabel)
    assertEquals("needs you", model(listOf(row("a", Status.NeedsInput))).countLabel)
    val running = model(listOf(row("a", Status.Working), row("b", Status.Working)))
    assertEquals(2, running.count)
    assertEquals("working", running.countLabel)
    assertEquals(0, model(emptyList()).count)
    assertEquals("need you", model(emptyList()).countLabel)
  }

  @Test fun saysBesideARowWhatItAsksThatItFailedOrThatItRuns() {
    assertEquals(Note("Run: x", Tone.Asks), note(row("a", Status.NeedsInput, asks = "Run: x")))
    assertEquals(Note("Needs you", Tone.Asks), note(row("a", Status.NeedsInput)))
    assertEquals(Note("Failed", Tone.Failed), note(row("a", Status.Error, asks = "Stopped with an error")))
    assertEquals(Note("Working", Tone.Working), note(row("a", Status.Working)))
    assertNull(note(row("a", Status.Idle)))
  }

  @Test fun asksToSignInWhenThePhoneIsSignedOut() {
    val m = WidgetModel(fixture("signed-out.json"))
    assertTrue(m.signedOut)
    assertEquals("Sign in on your phone", m.title)
    assertEquals("Arakun", m.header)
    assertNull(m.detail)
    assertTrue(m.rows.isEmpty())
    assertEquals(WidgetModel.HOME, m.url)
  }

  @Test fun readsNothingOrNonsenseAsSignedOut() {
    assertTrue(WidgetModel(null as String?).signedOut)
    assertTrue(WidgetModel("{nope").signedOut)
    assertTrue(WidgetModel("[]").signedOut)
    // Another version of the format: nothing this widget can draw.
    assertTrue(WidgetModel("""{"v":2,"at":1,"computer":"x","online":true,"sessions":[]}""").signedOut)
  }

  @Test fun readsAStateFromALaterPhoneAsDone() {
    val m = WidgetModel("""{"v":1,"at":1,"computer":"x","online":true,"sessions":[{"id":"a","title":"a","status":"paused"}]}""")
    assertEquals(Status.Idle, m.rows.single().status)
  }

  @Test fun redrawsForWhatItShowsAndNotForTheTime() {
    val a = model(listOf(row("a", Status.NeedsInput, asks = "Run: x")), at = 1_000)
    val later = model(listOf(row("a", Status.NeedsInput, asks = "Run: x")), at = 2_000)
    val other = model(listOf(row("a", Status.NeedsInput, asks = "Run: y")), at = 1_000)
    assertEquals(a.key, later.key)
    assertNotEquals(a.key, other.key)
    assertNotEquals(a.key, model(emptyList()).key)
  }

  @Test fun readsTheSessionBackFromItsLink() {
    assertEquals("s2", WidgetModel.session(WidgetModel.url("s2")))
    assertEquals("a b+c", WidgetModel.session(WidgetModel.url("a b+c")))
    assertNull(WidgetModel.session(WidgetModel.HOME))
    assertNull(WidgetModel.session("arakun://settings"))
    assertNull(WidgetModel.session("https://s/s2"))
    assertNull(WidgetModel.session("arakun://s/a/b"))
  }

  @Test fun fitsFewerRowsInAShorterWidget() {
    assertEquals(1, rowsFor(40))
    assertEquals(2, rowsFor(110))
    assertEquals(5, rowsFor(400))
  }
}
