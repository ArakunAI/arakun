package com.arakun.wear

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

private fun row(id: String, status: SessionStatus) = WatchRow(id = id, title = id, status = status)

private val snapshot = WatchSnapshot(v = 1, at = 1_000, computer = "studio", online = true, sessions = listOf(row("a", SessionStatus.NeedsInput), row("b", SessionStatus.Working)))
private val session = WatchSession(v = 1, id = "a", title = "a", status = SessionStatus.NeedsInput, entries = listOf(WatchEntry(1, EntryKind.Agent, "Done.")), queue = 0)

/** A map standing in for SharedPreferences, which a JVM test doesn't have. */
private class MapStore : Store {
  val values = mutableMapOf<String, String>()
  override fun get(key: String) = values[key]
  override fun put(key: String, value: String?) {
    if (value == null) values.remove(key) else values[key] = value
  }
}

class KeptTest {
  @Test fun keepsTheLastSnapshotAndItsWaitingCount() {
    val kept = Kept(MapStore())
    kept.save(snapshot)
    assertEquals(snapshot, kept.snapshot())
    assertEquals(1, kept.waiting)
  }

  @Test fun keepsTheOpenSession() {
    val kept = Kept(MapStore())
    kept.save(snapshot)
    kept.save(session)
    assertEquals(session, kept.session())
  }

  @Test fun forgetsEverythingWhenThePhoneSignsOut() {
    val store = MapStore()
    val kept = Kept(store)
    kept.save(snapshot)
    kept.save(session)
    kept.save(WatchSnapshot(v = 1, at = 2_000, computer = null, online = false, sessions = emptyList()))
    assertNull(kept.snapshot())
    assertNull(kept.session())
    assertEquals(0, kept.waiting)
    assertEquals(emptyMap<String, String>(), store.values)
  }

  @Test fun saysNothingOfAFreshSnapshot() {
    assertNull(freshness(snapshot, now = 1_119))
  }

  @Test fun saysHowOldAStaleSnapshotIs() {
    assertEquals("Updated 5 min ago", freshness(snapshot, now = 1_000 + 5 * 60))
    assertEquals("Updated 3 h ago", freshness(snapshot, now = 1_000 + 3 * 3600))
  }

  @Test fun saysOfflineWhileTheComputerIsAway() {
    assertEquals("Offline", freshness(snapshot.copy(online = false), now = 1_000))
  }
}
