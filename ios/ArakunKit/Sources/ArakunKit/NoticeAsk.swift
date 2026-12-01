// Answering from a notice, as docs/superpowers/specs/2026-11-28-answer-from-a-notice-design.md
// says: an `input` notice's `ask` names what the phone may answer without
// opening the session, the answer names the request it is for, and the
// computer replies `answered`. core/src/phone/notify.rs (`ask`) and
// core/src/phone/host.rs (`answered`) are the computer's half.
import Foundation

/// What a phone may answer straight from an `input` notice.
public enum NoticeAsk: Equatable, Sendable {
    /// A permission: a button per option.
    case permission(toolCallID: String, options: [Option])
    /// A question: a button per choice, or a typed reply when there are none.
    case question(toolCallID: String, choices: [String])

    public struct Option: Equatable, Sendable {
        public let id: String
        public let name: String
        /// `allow_once`, `allow_always`, `reject_once` or `reject_always`.
        public let kind: String

        public init(id: String, name: String, kind: String) {
            self.id = id
            self.name = name
            self.kind = kind
        }

        /// Whether it lets the agent go ahead, so the phone must be unlocked first.
        public var allows: Bool { kind.hasPrefix("allow") }
    }

    /// No more buttons than core sends, which is what Android shows.
    static let most = 3

    public var toolCallID: String {
        switch self {
        case .permission(let id, _), .question(let id, _): id
        }
    }

    /// Nil for what this app can't answer from a notice: an unknown type, no
    /// request named, or a permission without options.
    public init?(_ j: JSON) {
        guard let id = j["tool_call_id"].string, !id.isEmpty else { return nil }
        switch j["type"].str {
        case "permission":
            let options = j["options"].array.compactMap { o -> Option? in
                guard let oid = o["id"].string, !oid.isEmpty else { return nil }
                return Option(id: oid, name: o["name"].str.isEmpty ? oid : o["name"].str, kind: o["kind"].str)
            }
            guard !options.isEmpty, options.count <= Self.most else { return nil }
            self = .permission(toolCallID: id, options: options)
        case "question":
            let choices = j["choices"].array.compactMap(\.string)
            guard choices.count <= Self.most, !choices.contains(where: \.isEmpty) else { return nil }
            self = .question(toolCallID: id, choices: choices)
        default:
            return nil
        }
    }

    /// As core writes it, to keep in the shown notice until an action comes.
    public var json: [String: Any] {
        switch self {
        case .permission(let id, let options):
            ["type": "permission", "tool_call_id": id,
             "options": options.map { ["id": $0.id, "name": $0.name, "kind": $0.kind] }]
        case .question(let id, let choices):
            ["type": "question", "tool_call_id": id, "choices": choices]
        }
    }

    /// One button on the notice.
    public struct Action: Equatable, Sendable {
        /// What comes back when it is pressed: `option:<id>`, `choice:<n>` or `reply`.
        public let id: String
        public let title: String
        /// Allows a tool call: the phone must be unlocked first.
        public let unlock: Bool
        /// Denies: shown in red.
        public let destructive: Bool
        /// Opens a text field instead of answering at once.
        public let typed: Bool
    }

    public static let replyAction = "reply"

    /// The notice's buttons, in the order the computer sent them.
    public var actions: [Action] {
        switch self {
        case .permission(_, let options):
            options.map {
                Action(id: "option:\($0.id)", title: $0.name, unlock: $0.allows,
                       destructive: !$0.allows, typed: false)
            }
        case .question(_, let choices) where choices.isEmpty:
            [Action(id: Self.replyAction, title: "Reply", unlock: false, destructive: false, typed: true)]
        case .question(_, let choices):
            choices.enumerated().map {
                Action(id: "choice:\($0.offset)", title: $0.element, unlock: false, destructive: false, typed: false)
            }
        }
    }

    /// The notification category with these buttons. The same buttons give
    /// the same name, so the few kinds of permission reuse theirs.
    public var category: String {
        // FNV-1a: stable across launches, unlike `Hasher`.
        var h: UInt64 = 0xcbf2_9ce4_8422_2325
        for a in actions {
            for b in Array("\(a.id)\u{1f}\(a.title)\u{1f}\(a.unlock)\u{1e}".utf8) {
                h = (h ^ UInt64(b)) &* 0x100_0000_01b3
            }
        }
        return Self.categoryPrefix + String(h, radix: 16)
    }

    /// The categories made for notices start with this, so the ones no longer
    /// needed can be told apart.
    public static let categoryPrefix = "ask."

    /// The message that answers `session`'s request when `action` is pressed,
    /// with `typed` from the reply field. Nil for an action this ask doesn't have,
    /// or an empty reply.
    public func message(session: String, action: String, typed: String? = nil) -> [String: Any]? {
        switch self {
        case .permission(let id, let options):
            guard action.hasPrefix("option:"),
                  let option = options.first(where: { "option:\($0.id)" == action })
            else { return nil }
            return ["type": "permission", "session": session, "option": option.id, "tool_call_id": id]
        case .question(let id, let choices):
            let answer: String
            if action == Self.replyAction, choices.isEmpty {
                answer = (typed ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                guard !answer.isEmpty else { return nil }
            } else if action.hasPrefix("choice:"), let n = Int(action.dropFirst("choice:".count)),
                      choices.indices.contains(n) {
                answer = choices[n]
            } else {
                return nil
            }
            return ["type": "answer", "session": session, "answers": [answer], "tool_call_id": id]
        }
    }

    /// What `answered` says about this request: whether the answer reached it,
    /// or nil when the message is about something else.
    public func outcome(_ msg: JSON, session: String) -> Bool? {
        guard msg["type"].str == "answered", msg["id"].str == session,
              msg["tool_call_id"].str == toolCallID
        else { return nil }
        return msg["ok"].bool
    }

    /// Whether the computer's `inbox` lists `session`, so it is the computer
    /// the notice came from: a notice doesn't name it. Nil for another message.
    public static func inbox(_ msg: JSON, lists session: String) -> Bool? {
        guard msg["type"].str == "inbox" else { return nil }
        return msg["sessions"].array.contains { $0["id"].str == session }
    }
}
