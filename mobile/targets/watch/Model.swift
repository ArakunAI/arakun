import Foundation

// What the watch's screens say, worked out apart from them so it can be
// tested on a Mac (targets/watch-tests). The views only lay this out.

/// The list as the phone groups it (src/lib/sessions.ts `inboxGroups`).
struct Groups: Equatable {
    var needs: [WatchRow] = []
    var working: [WatchRow] = []
    var done: [WatchRow] = []

    var isEmpty: Bool { needs.isEmpty && working.isEmpty && done.isEmpty }
}

/// The phone already ordered the rows; this only splits them.
func groups(_ rows: [WatchRow]) -> Groups {
    var g = Groups()
    for row in rows {
        if row.status.needsYou { g.needs.append(row) } else if row.status == .working { g.working.append(row) } else { g.done.append(row) }
    }
    return g
}

/// The line under a row's title.
enum RowLine: Equatable {
    /// What it asks of you.
    case asks(String)
    /// Why it stopped.
    case failed(String)
    /// Its project and how long ago it changed.
    case quiet(String)
}

func line(_ row: WatchRow, now: Int) -> RowLine? {
    switch row.status {
    case .needsInput: return row.asks.map(RowLine.asks) ?? .asks(Strings.status(.needsInput))
    case .error: return .failed(row.asks ?? Strings.status(.error))
    case .working, .idle:
        let parts = [row.project, row.updated.map { age(now - $0) }].compactMap { $0 }
        return parts.isEmpty ? nil : .quiet(parts.joined(separator: " · "))
    }
}

/// How long ago, short enough for a row: "now", "5 min", "3 h", "2 d".
func age(_ seconds: Int) -> String {
    switch seconds {
    case ..<60: return Strings.now
    case ..<3600: return Strings.minutes(seconds / 60)
    case ..<86_400: return Strings.hours(seconds / 3600)
    default: return Strings.days(seconds / 86_400)
    }
}

/// A place as the phone's list names it (src/lib/places.ts `placeLabel`).
func title(_ place: WatchPlace) -> String {
    place.env.map { "\(place.project) · \($0)" } ?? place.project
}

/// The button Double Tap presses: what lets a permission go ahead once. A question has none.
func mainOption(_ ask: WatchAsk) -> WatchOption? {
    guard ask.kind == .permission else { return nil }
    return ask.options?.first(where: \.allows)
}

/// The command that sends `words` to a session: the answer to a question that takes words, a prompt otherwise.
func reply(_ words: String, to session: WatchSession) -> WatchCommand? {
    let text = words.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !text.isEmpty else { return nil }
    if let ask = session.ask, ask.kind == .reply, let call = ask.call { return .answerWords(session.id, call: call, text: text) }
    return .send(session.id, text: text)
}

/// What the top of the list says when it is not live: the phone out of
/// reach, the computer away, or an old list. Nil while it is current.
func notice(_ s: WatchSnapshot, reachable: Bool, now: Int) -> String? {
    let minutes = (now - s.at) / 60
    let old = minutes >= 2 ? Strings.updated(minutes: minutes) : nil
    if !reachable { return [Strings.why(.offline), old].compactMap { $0 }.joined(separator: " ") }
    if !s.online { return Strings.computerOffline(s.computer ?? "") }
    return old
}

/// A list the phone sent for the widgets has no places, computers or label:
/// those are the watch app's own (src/watch/format.ts `widgetSnapshot`). It
/// takes them from the list on screen, so the plus button and the computer
/// switch do not come and go.
func keepingExtras(_ list: WatchSnapshot, of old: WatchSnapshot?) -> WatchSnapshot {
    guard let old, list.label == nil, old.label != nil, list.computer == old.computer else { return list }
    return WatchSnapshot(v: list.v, at: list.at, computer: list.computer, online: list.online, sessions: list.sessions,
                         label: old.label, places: list.places ?? old.places, computers: list.computers ?? old.computers)
}

/// Whether a failed command is worth sending again: only when it never arrived.
func canRetry(_ why: Why?) -> Bool { why == .offline || why == nil }
