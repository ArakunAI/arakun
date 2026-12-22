// What the Live Activity shows, and how it is opened. The computer seals an
// update as it seals a notice (WebPush.swift), and Apple hands it to the
// activity with none of our code in between, so the activity opens it while
// it draws. iOS keeps the Keychain from it then, so these keys are a pair of
// their own, in the App Group; the notices' keys stay in the Keychain.
// core/src/phone/live.rs writes an update.
import CryptoKit
import Foundation

/// The session the activity names, and how many more there are.
public struct LiveUpdate: Equatable, Sendable {
    /// A state from a newer computer shows as done, the quietest.
    public enum Status: String, Sendable {
        case working
        case needsInput = "needs_input"
        case error
        case idle
    }

    static let version = 1

    /// Unix seconds when the computer wrote it.
    public let at: Int
    public let session: String
    public let title: String
    public let status: Status
    /// Unix seconds when the turn started; nil when the computer can't tell.
    public let since: Int?
    /// What a waiting session asks.
    public let asks: String
    /// How many sessions work and how many wait on the person, this one counted.
    public let working: Int
    public let waiting: Int

    public init?(json data: Data) {
        guard let j = JSON.parse(data), j["v"].int == Self.version, let id = j["id"].string, !id.isEmpty else { return nil }
        at = j["at"].int ?? 0
        session = id
        title = j["title"].str
        status = Status(rawValue: j["status"].str) ?? .idle
        since = j["since"].int
        asks = j["asks"].str
        working = max(0, j["working"].int ?? 0)
        waiting = max(0, j["waiting"].int ?? 0)
    }

    public var name: String { title.isEmpty ? LiveWords.untitled : title }

    /// Under the title: what the session does, asks or came to.
    public var line: String {
        switch status {
        case .working: [LiveWords.working, more].compactMap { $0 }.joined(separator: " \u{b7} ")
        case .needsInput: asks.isEmpty ? LiveWords.needsYou : asks
        case .error: LiveWords.failed
        case .idle: LiveWords.done
        }
    }

    /// The others: "1 more needs you", "2 more working", or both. Nil when there are none.
    public var more: String? {
        let waits = waiting - (status == .needsInput || status == .error ? 1 : 0)
        let works = working - (status == .working ? 1 : 0)
        let parts = [waits > 0 ? LiveWords.moreWaiting(waits) : nil, works > 0 ? LiveWords.moreWorking(works) : nil].compactMap { $0 }
        return parts.isEmpty ? nil : parts.joined(separator: " \u{b7} ")
    }

    /// When the clock started, while the session works.
    public var started: Date? {
        status == .working ? since.map { Date(timeIntervalSince1970: TimeInterval($0)) } : nil
    }

    /// How long a finished turn took, `12:40` or `1:02:03`.
    public var took: String? {
        guard status == .idle, let since, at >= since else { return nil }
        let (h, m, s) = ((at - since) / 3600, (at - since) / 60 % 60, (at - since) % 60)
        return h > 0 ? String(format: "%d:%02d:%02d", h, m, s) : String(format: "%d:%02d", m, s)
    }

    public var written: Date { Date(timeIntervalSince1970: TimeInterval(at)) }

    /// A sealed update, as the activity's state carries it. Nil when it does not open.
    public static func open(_ e: String, keys: PushKeys?) -> LiveUpdate? {
        guard let keys, let body = Base64URL.decode(e), let plain = try? WebPush.decrypt(body, keys: keys) else { return nil }
        return LiveUpdate(json: plain)
    }
}

/// The activity's words, as the widgets and the app's list say them.
public enum LiveWords {
    public static let app = "Arakun"
    public static let untitled = "Untitled session"
    public static let working = "Working"
    public static let needsYou = "Needs you"
    public static let failed = "Stopped with an error"
    public static let failedShort = "Failed"
    public static let done = "Done"
    /// Shown for an update that does not open.
    public static let closed = "Open Arakun to see what changed."

    static func moreWorking(_ count: Int) -> String { "\(count) more working" }
    static func moreWaiting(_ count: Int) -> String { count == 1 ? "1 more needs you" : "\(count) more need you" }
}

/// The activity's own key pair, in a file of the App Group: readable after
/// the first unlock, and left out of backups.
public struct LiveKeyStore: Sendable {
    let file: URL?

    public init(folder: URL? = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: WidgetPatch.group)) {
        file = folder?.appendingPathComponent("live-keys")
    }

    public func load() -> PushKeys? {
        file.flatMap { try? Data(contentsOf: $0) }.flatMap(PushKeys.init(stored:))
    }

    /// The keys kept, or new ones kept now. Nil when they could not be kept.
    public func loadOrMake() -> PushKeys? {
        if let keys = load() { return keys }
        guard var file else { return nil }
        let keys = PushKeys.generate()
        do {
            #if os(iOS)
            try keys.stored.write(to: file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
            #else
            try keys.stored.write(to: file, options: .atomic)
            #endif
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try file.setResourceValues(values)
            return keys
        } catch {
            return nil
        }
    }

    /// Signed out: updates sealed to the old keys no longer open.
    public func forget() {
        if let file { try? FileManager.default.removeItem(at: file) }
    }
}
