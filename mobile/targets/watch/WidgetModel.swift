import Foundation

// What a widget says of the last list the phone sent: on the watch face, in
// the Smart Stack, and on the iPhone's Home and Lock Screen. The watch app and
// every widget target compile this file (targets/share.js copies it into the
// widget targets at prebuild), so they agree on the words and on the link.

struct WidgetModel: Equatable {
    /// How many sessions wait on the person.
    let waiting: Int
    let working: Int
    /// The first session that waits, which the widget names and opens.
    let first: WatchRow?
    /// The rows a list widget shows: what waits, then what runs, then the rest, as the phone ordered them.
    let rows: [WatchRow]
    /// Nil while the phone is signed out.
    let computer: String?
    /// Unix seconds when the phone wrote the list.
    let at: Int

    init(_ snapshot: WatchSnapshot?) {
        let rows = snapshot?.computer == nil ? [] : snapshot?.sessions ?? []
        self.rows = rows
        waiting = rows.filter(\.status.needsYou).count
        working = rows.filter { $0.status == .working }.count
        first = rows.first(where: \.status.needsYou)
        computer = snapshot?.computer
        at = snapshot?.at ?? 0
    }

    /// The JSON the phone wrote; anything else reads as signed out.
    init(json: String?) {
        guard let json, case .value(let s) = decode(WatchSnapshot.self, from: Data(json.utf8)) else { self.init(nil); return }
        self.init(s)
    }

    var signedOut: Bool { computer == nil }

    /// "2 need you", or "Nothing needs you".
    var headline: String {
        if signedOut { return WidgetWords.signIn }
        return waiting == 0 ? WidgetWords.nothing : WidgetWords.needYou(waiting)
    }

    /// The first line of a card: the session that waits, or that nothing does.
    var title: String {
        if signedOut { return WidgetWords.signIn }
        guard let first else { return WidgetWords.nothing }
        return first.title.isEmpty ? WidgetWords.untitled : first.title
    }

    /// Under it: what that session asks, or how many run. Nil when there is nothing to add.
    var detail: String? {
        if signedOut { return nil }
        if let first { return first.asks ?? WidgetWords.needsYou }
        return working > 0 ? WidgetWords.working(working) : nil
    }

    /// How many more wait behind the first, for a card with one more line.
    var more: String? { waiting > 1 ? WidgetWords.more(waiting - 1) : nil }

    /// One line for the watch face and above the Lock Screen's clock.
    var inline: String {
        if signedOut { return WidgetWords.signIn }
        switch waiting {
        case 0: return working > 0 ? WidgetWords.working(working) : WidgetWords.nothing
        case 1: return WidgetWords.oneSession
        default: return WidgetWords.sessions(waiting)
        }
    }

    /// The number a small shape shows: what waits, or what runs when nothing does.
    var count: Int { waiting > 0 ? waiting : working }
    /// The words under that number.
    var countLabel: String {
        if waiting == 1 { return WidgetWords.oneWaitingLabel }
        return waiting == 0 && working > 0 ? WidgetWords.workingLabel : WidgetWords.waitingLabel
    }

    var updated: Date { Date(timeIntervalSince1970: TimeInterval(at)) }

    /// How much the Smart Stack should want to show it: on top while something waits.
    var relevance: Float { waiting > 0 ? 100 : working > 0 ? 10 : 0 }

    /// What a tap opens: the session that waits, or the app.
    var url: URL { first.flatMap { Self.url(session: $0.id) } ?? Self.home }

    /// What the watch redraws its widgets for: a change in this, not in the list's time.
    var key: String { [String(waiting), String(working), first?.id ?? "", first?.asks ?? "", computer ?? ""].joined(separator: "\u{1f}") }

    static let home = URL(string: "arakun://")!

    /// `arakun://s/<id>`, which the phone app's router opens as its session route too.
    static func url(session id: String) -> URL? {
        var parts = URLComponents()
        parts.scheme = "arakun"
        parts.host = "s"
        parts.path = "/" + id
        return parts.url
    }

    /// The session a widget's link names; nil for any other link.
    static func session(in url: URL) -> String? {
        guard url.scheme == "arakun", url.host == "s" else { return nil }
        let id = url.path.dropFirst()
        return id.isEmpty || id.contains("/") ? nil : String(id)
    }
}

/// How a row's note is colored.
enum WidgetTone: Equatable {
    case asks, failed, working
}

/// What a list widget says beside a row's title: what it asks, that it failed or that it runs. A done session has none.
func note(for row: WatchRow) -> (text: String, tone: WidgetTone)? {
    switch row.status {
    case .needsInput: return (row.asks ?? WidgetWords.needsYou, .asks)
    case .error: return (WidgetWords.failed, .failed)
    case .working: return (WidgetWords.workingWord, .working)
    case .idle: return nil
    }
}

/// The widgets' words, as the phone's list says them (src/lib/format.ts).
enum WidgetWords {
    static let app = "Arakun"
    static let nothing = "Nothing needs you"
    static let needsYou = "Needs you"
    static let signIn = "Sign in on your phone"
    static let untitled = "Untitled session"
    static let oneSession = "1 session needs you"
    static let description = "The session that needs you, and what it asks."
    static let countDescription = "How many sessions need you."
    static let waitingLabel = "need you"
    static let oneWaitingLabel = "needs you"
    static let workingLabel = "working"
    static let workingWord = "Working"
    static let failed = "Failed"
    /// On the iPhone, where the widget is on the phone itself.
    static let signInHere = "Open Arakun to sign in"
    static let listDescription = "The sessions that need you, and what they ask."

    static func needYou(_ count: Int) -> String { count == 1 ? "1 needs you" : "\(count) need you" }
    static func sessions(_ count: Int) -> String { "\(count) sessions need you" }
    static func working(_ count: Int) -> String { "\(count) working" }
    static func more(_ count: Int) -> String { count == 1 ? "+1 more needs you" : "+\(count) more need you" }
}
