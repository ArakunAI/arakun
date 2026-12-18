package com.arakun.wear

/** Where Kept writes: SharedPreferences on the watch, a map in the tests. */
interface Store {
  fun get(key: String): String?
  /** Null removes the key. */
  fun put(key: String, value: String?)
}

/**
 * What the watch keeps between launches: the last snapshot, the session
 * open, and the number of waiting sessions, which the Tile reads.
 */
class Kept(private val store: Store) {
  fun save(s: WatchSnapshot) {
    // Signed out: nothing of the account stays on the watch.
    if (s.computer == null) {
      for (key in listOf(SNAPSHOT, SESSION, WAITING)) store.put(key, null)
      return
    }
    store.put(SNAPSHOT, json.encodeToString(WatchSnapshot.serializer(), s))
    store.put(WAITING, s.waiting.toString())
  }

  fun save(s: WatchSession) = store.put(SESSION, json.encodeToString(WatchSession.serializer(), s))

  fun snapshot(): WatchSnapshot? = store.get(SNAPSHOT)?.let { runCatching { json.decodeFromString(WatchSnapshot.serializer(), it) }.getOrNull() }

  fun session(): WatchSession? = store.get(SESSION)?.let { runCatching { json.decodeFromString(WatchSession.serializer(), it) }.getOrNull() }

  val waiting: Int get() = store.get(WAITING)?.toIntOrNull() ?: 0

  private companion object {
    const val SNAPSHOT = "snapshot"
    const val SESSION = "session"
    const val WAITING = "waiting"
  }
}

/**
 * What the list says of how current it is: nothing while fresh, "Offline"
 * while the computer is away, "Updated 5 min ago" once the phone has been
 * quiet for more than two minutes.
 */
fun freshness(s: WatchSnapshot, now: Long): String? {
  if (!s.online) return Strings.OFFLINE
  val minutes = (now - s.at) / 60
  return if (minutes >= 2) Strings.updated(minutes) else null
}
