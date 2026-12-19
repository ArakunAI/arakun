package com.arakun.wear

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

private const val NOW = 1_765_900_000L

private fun row(id: String, status: SessionStatus, project: String? = null, updated: Long? = null, asks: String? = null) =
  WatchRow(id = id, title = id, project = project, status = status, updated = updated, asks = asks)

private fun session(ask: WatchAsk?) = WatchSession(v = 1, id = "s1", title = "t", status = SessionStatus.NeedsInput, entries = emptyList(), ask = ask, queue = 0)

private fun snapshot(at: Long, online: Boolean = true, sessions: List<WatchRow> = emptyList()) =
  WatchSnapshot(v = 1, at = at, computer = "studio", online = online, sessions = sessions)

/** The same cases as the Apple Watch app's targets/watch-tests/ModelTests.swift. */
class ModelTest {
  @Test fun splitsTheListIntoWhatWaitsWhatRunsAndTheRest() {
    val g = groups(listOf(row("a", SessionStatus.NeedsInput), row("b", SessionStatus.Error), row("c", SessionStatus.Working), row("d", SessionStatus.Idle)))
    assertEquals(listOf("a", "b"), g.needs.map { it.id })
    assertEquals(listOf("c"), g.working.map { it.id })
    assertEquals(listOf("d"), g.done.map { it.id })
    assertTrue(groups(emptyList()).isEmpty)
  }

  @Test fun saysWhatAWaitingRowAsks() {
    assertEquals(RowLine.Asks("Run: npm test"), line(row("a", SessionStatus.NeedsInput, project = "web", asks = "Run: npm test"), NOW))
    assertEquals(RowLine.Asks("Needs you"), line(row("a", SessionStatus.NeedsInput), NOW))
  }

  @Test fun saysWhyAFailedRowStopped() {
    assertEquals(RowLine.Failed("Stopped with an error"), line(row("a", SessionStatus.Error, asks = "Stopped with an error"), NOW))
    assertEquals(RowLine.Failed("Failed"), line(row("a", SessionStatus.Error), NOW))
  }

  @Test fun saysAQuietRowsProjectAndAge() {
    assertEquals(RowLine.Quiet("web · 2 min"), line(row("a", SessionStatus.Working, project = "web", updated = NOW - 120), NOW))
    assertEquals(RowLine.Quiet("2 h"), line(row("a", SessionStatus.Idle, updated = NOW - 7200), NOW))
    assertEquals(RowLine.Quiet("core"), line(row("a", SessionStatus.Idle, project = "core"), NOW))
    assertNull(line(row("a", SessionStatus.Idle), NOW))
  }

  @Test fun saysAnAgeInTheLargestUnitThatFits() {
    assertEquals("now", age(-5))
    assertEquals("now", age(59))
    assertEquals("1 min", age(60))
    assertEquals("59 min", age(3599))
    assertEquals("1 h", age(3600))
    assertEquals("3 d", age(86_400L * 3))
  }

  @Test fun namesAPlaceWithItsEnvironment() {
    assertEquals("web", title(WatchPlace(path = "/w/web", project = "web", env = null)))
    assertEquals("web · fix-login", title(WatchPlace(path = "/w/x", project = "web", env = "fix-login")))
  }

  @Test fun picksTheOptionThatAllowsOnceAsTheMainButton() {
    val options = listOf(WatchOption("no", "Deny", "deny"), WatchOption("yes", "Allow", "allow"))
    assertEquals("yes", mainOption(WatchAsk(AskKind.Permission, call = "t1", text = "Run: x", options = options))?.id)
    // A question's options have no kind, and none of them is the main one.
    val choices = listOf(WatchOption("a", "a"), WatchOption("b", "b"))
    assertNull(mainOption(WatchAsk(AskKind.Question, call = "q1", text = "Which?", options = choices)))
    assertNull(mainOption(WatchAsk(AskKind.Permission, call = "t1", text = "Run: x", options = listOf(options[0]))))
  }

  @Test fun sendsWordsAsAPromptOrAsTheAnswerToAQuestionThatTakesWords() {
    assertEquals(WatchCommand.Send("s1", "Continue"), reply("  Continue \n", session(null)))
    assertEquals(WatchCommand.AnswerWords("s1", "q1", "staging"), reply("staging", session(WatchAsk(AskKind.Reply, call = "q1", text = "Which?"))))
    // A permission is answered by its buttons: words beside it are a prompt.
    assertEquals(WatchCommand.Send("s1", "wait"), reply("wait", session(WatchAsk(AskKind.Permission, call = "t1", text = "Run: x"))))
    assertNull(reply("   ", session(null)))
  }

  @Test fun saysNothingAboveAListThatIsCurrent() {
    assertNull(notice(snapshot(at = NOW - 60), reachable = true, now = NOW))
  }

  @Test fun saysHowOldAListIsAndWhy() {
    val old = snapshot(at = NOW - 12 * 60)
    assertEquals("Updated 12 min ago", notice(old, reachable = true, now = NOW))
    assertEquals("Couldn't reach your phone. Updated 12 min ago", notice(old, reachable = false, now = NOW))
    val away = snapshot(at = NOW, online = false)
    assertEquals("studio is offline", notice(away, reachable = true, now = NOW))
    assertEquals("Couldn't reach your phone.", notice(away, reachable = false, now = NOW))
  }

  @Test fun keepsThePlacesAndComputersWhenAListForTheWidgetsComes() {
    val place = WatchPlace(path = "/w/web", project = "web", env = null)
    val full = WatchSnapshot(v = 1, at = NOW, computer = "studio", online = true, sessions = emptyList(), label = "studio-7f3a", places = listOf(place))
    val list = snapshot(at = NOW + 60, sessions = listOf(row("a", SessionStatus.NeedsInput)))
    val kept = keepingExtras(list, full)
    assertEquals("studio-7f3a", kept.label)
    assertEquals(listOf(place), kept.places)
    assertEquals(listOf("a"), kept.sessions.map { it.id })
    assertEquals(NOW + 60, kept.at)
    // Another computer's list, or the first one, stands as it came.
    val other = WatchSnapshot(v = 1, at = NOW, computer = "macbook", online = true, sessions = emptyList())
    assertEquals(other, keepingExtras(other, full))
    assertEquals(list, keepingExtras(list, null))
    assertEquals(full, keepingExtras(full, list))
  }

  @Test fun triesAgainOnlyWhatNeverArrived() {
    assertTrue(canRetry(Why.Offline))
    assertFalse(canRetry(Why.Gone))
    assertFalse(canRetry(Why.Taken))
  }

  @Test fun describesAComputerForTalkBack() {
    assertEquals("Online, Picked", describe(WatchComputer("a", "studio", online = true), picked = true))
    assertEquals("Offline", describe(WatchComputer("b", "laptop", online = false), picked = false))
  }

  @Test fun namesTheFirstWaitingSessionOnTheTile() {
    val s = snapshot(at = NOW, sessions = listOf(row("c", SessionStatus.Working), row("a", SessionStatus.NeedsInput, asks = "Run: npm test"), row("b", SessionStatus.Error)))
    assertEquals(TileView("2 sessions need you", title = "a", detail = "Run: npm test", open = "a"), tile(s))
  }

  @Test fun countsTheWorkingSessionsWhenNothingWaits() {
    assertEquals(TileView("Nothing needs you", detail = "2 sessions working"), tile(snapshot(at = NOW, sessions = listOf(row("a", SessionStatus.Working), row("b", SessionStatus.Working), row("c", SessionStatus.Idle)))))
    assertEquals(TileView("Nothing needs you"), tile(snapshot(at = NOW)))
  }

  @Test fun asksToSignInOnTheTileWithoutASnapshot() {
    assertEquals(TileView("Sign in on your phone"), tile(null))
  }
}
