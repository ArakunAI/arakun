import Foundation

// Every word the watch app shows, in one place so it can be translated later.
// The same words as the phone app (src/lib/format.ts and the session screen).
enum Strings {
    static let sessions = "Sessions"
    static let noSessions = "No sessions yet"
    static let noSessionsHint = "Start one here or on your computer."
    static let needsYou = "Needs you"
    static let working = "Working"
    static let done = "Done"
    static let newSession = "New session"
    static let computers = "Computers"
    static let whereToStart = "Where"
    static let prompt = "What should it do?"
    static let starting = "Starting"
    static let noPlaces = "Open a project in Arakun on your computer first."
    static let allow = "Allow"
    static let deny = "Deny"
    static let dictate = "Dictate"
    static let quickReplies = ["Continue", "Yes", "No", "Run the tests"]
    static let now = "now"
    static let picked = "Picked"
    static let online = "Online"
    static let signIn = "Sign in on your phone"
    static let signInHint = "Open Arakun on your iPhone and pick a computer."
    static let update = "Update Arakun on your phone."
    static let offline = "Offline"
    static let reply = "Reply"
    static let stop = "Stop"
    static let stopTitle = "Stop this turn?"
    static let cancel = "Cancel"
    static let sent = "Sent"
    static let tryAgain = "Try again"
    static let onPhone = "Answer this on your phone."
    static let thinking = "Thinking"
    static let untitled = "Untitled session"

    static func status(_ s: SessionStatus) -> String {
        switch s {
        case .working: return "Working"
        case .needsInput: return "Needs you"
        case .error: return "Failed"
        case .idle: return "Done"
        }
    }

    static func why(_ why: Why?) -> String {
        switch why {
        case .gone: return "This session is gone."
        case .taken: return "Already answered."
        case .update: return update
        case .bad: return "Your phone didn't understand that. Update Arakun."
        case .offline, nil: return "Couldn't reach your phone."
        }
    }

    static func minutes(_ n: Int) -> String { "\(n) min" }
    static func hours(_ n: Int) -> String { "\(n) h" }
    static func days(_ n: Int) -> String { "\(n) d" }

    /// A group's heading, with its count when it is the one that waits.
    static func needsYou(_ count: Int) -> String { "\(needsYou) · \(count)" }

    static func computerOffline(_ name: String) -> String { name.isEmpty ? offline : "\(name) is offline" }
    static let computerOfflineHint = "Arakun must be running on it."

    static func queued(_ count: Int) -> String { count == 1 ? "1 prompt waits for its turn" : "\(count) prompts wait for their turn" }

    /// "Updated 5 min ago", once a snapshot is more than two minutes old.
    static func updated(minutes: Int) -> String {
        minutes < 60 ? "Updated \(minutes) min ago" : "Updated \(minutes / 60) h ago"
    }
}
