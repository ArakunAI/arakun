import Foundation

/// What the watch keeps between launches: the last snapshot, the session open,
/// and the number of waiting sessions, which the complication reads
/// (targets/watch-widget). On the watch they live in the App Group the two share.
struct Kept {
    /// The App Group's name; expo-target.config.js of both targets gives them it.
    static let group = "group.com.arakun.ios.watch"
    /// The complication reads this key; its Complication.swift names it too.
    static let waitingKey = "waiting"

    let defaults: UserDefaults

    /// The App Group's store, or the app's own where there is none (a simulator without signing).
    static var shared: Kept { Kept(defaults: UserDefaults(suiteName: group) ?? .standard) }

    func save(_ s: WatchSnapshot) {
        // Signed out: nothing of the account stays on the watch.
        guard s.computer != nil else {
            for key in ["snapshot", "session", Self.waitingKey] { defaults.removeObject(forKey: key) }
            return
        }
        defaults.set(try? JSONEncoder().encode(s), forKey: "snapshot")
        defaults.set(s.waiting, forKey: Self.waitingKey)
    }

    func save(_ s: WatchSession) {
        defaults.set(try? JSONEncoder().encode(s), forKey: "session")
    }

    func snapshot() -> WatchSnapshot? { read("snapshot") }
    func session() -> WatchSession? { read("session") }
    var waiting: Int { defaults.integer(forKey: Self.waitingKey) }

    private func read<T: Decodable>(_ key: String) -> T? {
        defaults.data(forKey: key).flatMap { try? JSONDecoder().decode(T.self, from: $0) }
    }
}

/// What the list says of how current it is: nothing while fresh, "Offline"
/// while the computer is away, "Updated 5 min ago" once the phone has been
/// quiet for more than two minutes.
func freshness(_ s: WatchSnapshot, now: Int) -> String? {
    if !s.online { return Strings.offline }
    let minutes = (now - s.at) / 60
    return minutes >= 2 ? Strings.updated(minutes: minutes) : nil
}
