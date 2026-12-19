import Foundation

// What the phone sends the watch and what the watch sends back: the format
// src/watch/format.ts writes and reads. Change the two, and test/watch,
// together; targets/watch-tests reads the same fixtures as format.test.ts.

/// The format's version (`WATCH_V`). A message of another version asks for an update.
let watchVersion = 1

enum SessionStatus: String, Codable {
    case working
    case needsInput = "needs_input"
    case error
    case idle

    /// A state from a later phone shows as done, the quietest.
    init(from decoder: Decoder) throws {
        self = Self(rawValue: try decoder.singleValueContainer().decode(String.self)) ?? .idle
    }

    /// Waits on the person: a question, a permission or a failed run.
    var needsYou: Bool { self == .needsInput || self == .error }
}

struct WatchRow: Codable, Hashable, Identifiable {
    let id: String
    let title: String
    let project: String?
    let status: SessionStatus
    let updated: Int?
    let asks: String?
    /// The permission it waits on, which the list can allow or deny without opening it.
    let call: String?

    init(id: String, title: String, project: String? = nil, status: SessionStatus, updated: Int? = nil, asks: String? = nil, call: String? = nil) {
        self.id = id
        self.title = title
        self.project = project
        self.status = status
        self.updated = updated
        self.asks = asks
        self.call = call
    }
}

/// Where a session can start; `path` is what `start` names.
struct WatchPlace: Codable, Hashable, Identifiable {
    let path: String
    let project: String
    /// The environment's name, when it is not the project's.
    let env: String?
    var id: String { path }
}

/// One of the account's computers; `label` is what `pick` names.
struct WatchComputer: Codable, Hashable, Identifiable {
    let label: String
    let name: String
    let online: Bool
    var id: String { label }
}

struct WatchSnapshot: Codable, Equatable {
    let v: Int
    /// Unix seconds when the phone wrote it.
    let at: Int
    /// Nil once the phone signed out: the watch forgets everything.
    let computer: String?
    let online: Bool
    let sessions: [WatchRow]
    /// The picked computer's label. Nil from a phone that can't switch computers.
    let label: String?
    /// Nil from a phone or a computer that can't start a session for the watch.
    let places: [WatchPlace]?
    /// The account's computers, once the watch asked for them.
    let computers: [WatchComputer]?

    init(v: Int = watchVersion, at: Int, computer: String?, online: Bool, sessions: [WatchRow], label: String? = nil, places: [WatchPlace]? = nil, computers: [WatchComputer]? = nil) {
        self.v = v
        self.at = at
        self.computer = computer
        self.online = online
        self.sessions = sessions
        self.label = label
        self.places = places
        self.computers = computers
    }

    /// How many sessions wait on the person, which the complication shows.
    var waiting: Int { sessions.filter(\.status.needsYou).count }
}

enum EntryKind: String, Codable {
    case user, agent, tool, thought, notice

    /// A kind from a later phone shows as a muted line.
    init(from decoder: Decoder) throws {
        self = Self(rawValue: try decoder.singleValueContainer().decode(String.self)) ?? .notice
    }
}

struct WatchEntry: Codable, Equatable, Identifiable {
    let n: Int
    let kind: EntryKind
    let text: String
    var id: Int { n }
}

struct WatchOption: Codable, Equatable, Identifiable {
    let id: String
    let label: String
    /// `allow` or `deny` on a permission's option; nil on a question's, and for a kind from a later phone.
    let kind: String?

    init(id: String, label: String, kind: String? = nil) {
        self.id = id
        self.label = label
        self.kind = kind
    }

    var allows: Bool { kind == "allow" }
    var denies: Bool { kind == "deny" }
}

enum AskKind: String, Codable {
    /// Buttons: an option's id goes back.
    case permission, question
    /// Words go back.
    case reply
    /// Answered on the phone only: a secret, or more than one question.
    case phone

    init(from decoder: Decoder) throws {
        self = Self(rawValue: try decoder.singleValueContainer().decode(String.self)) ?? .phone
    }
}

struct WatchAsk: Codable, Equatable {
    let kind: AskKind
    let call: String?
    let text: String
    let options: [WatchOption]?
}

struct WatchSession: Codable, Equatable {
    let v: Int
    let id: String
    let title: String
    let status: SessionStatus
    let entries: [WatchEntry]
    let ask: WatchAsk?
    /// Prompts waiting for the turn to end.
    let queue: Int
}

/// A message read: its value, a version this watch doesn't know, or not the format at all.
enum Decoded<T> {
    case value(T)
    case update
    case bad
}

private struct Version: Decodable { let v: Int }

func decode<T: Decodable>(_ type: T.Type, from data: Data) -> Decoded<T> {
    // The version first, so a later phone's new fields ask for an update instead of failing.
    guard let version = try? JSONDecoder().decode(Version.self, from: data) else { return .bad }
    guard version.v == watchVersion else { return .update }
    guard let value = try? JSONDecoder().decode(type, from: data) else { return .bad }
    return .value(value)
}

enum WatchCommand: Equatable {
    case list
    case open(String)
    case close(String)
    case send(String, text: String)
    case answer(String, call: String, option: String)
    case answerWords(String, call: String, text: String)
    case stop(String)
    /// From the list, which has no options: the permission's allow-once or reject-once one.
    case choose(String, call: String, allow: Bool)
    /// A new session in the place at `env`, with `text` as its first prompt.
    case start(env: String, text: String)
    case computers
    case pick(String)

    private var fields: [String: Any] {
        switch self {
        case .list: return ["do": "list"]
        case .open(let id): return ["do": "open", "id": id]
        case .close(let id): return ["do": "close", "id": id]
        case .send(let id, let text): return ["do": "send", "id": id, "text": text]
        case .answer(let id, let call, let option): return ["do": "answer", "id": id, "call": call, "option": option]
        case .answerWords(let id, let call, let text): return ["do": "answer", "id": id, "call": call, "text": text]
        case .stop(let id): return ["do": "stop", "id": id]
        case .choose(let id, let call, let allow): return ["do": "answer", "id": id, "call": call, "choice": allow ? "allow" : "deny"]
        case .start(let env, let text): return ["do": "start", "env": env, "text": text]
        case .computers: return ["do": "computers"]
        case .pick(let label): return ["do": "pick", "label": label]
        }
    }

    func json() -> Data {
        var all = fields
        all["v"] = watchVersion
        // Only strings and a number: it always serializes.
        return try! JSONSerialization.data(withJSONObject: all, options: [.sortedKeys])
    }
}

enum Why: String, Codable {
    case offline, gone, taken, update, bad

    init(from decoder: Decoder) throws {
        self = Self(rawValue: try decoder.singleValueContainer().decode(String.self)) ?? .bad
    }
}

struct WatchReply: Codable, Equatable {
    let ok: Bool
    let why: Why?
    /// The session a `start` made.
    let id: String?

    init(ok: Bool, why: Why? = nil, id: String? = nil) {
        self.ok = ok
        self.why = why
        self.id = id
    }

    /// The phone's answer; one that can't be read counts as not reaching it.
    static func read(_ data: Data) -> WatchReply {
        (try? JSONDecoder().decode(WatchReply.self, from: data)) ?? WatchReply(ok: false, why: .offline)
    }
}
