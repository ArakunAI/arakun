import Foundation

// Every word the watch app shows, in one place so it can be translated later.
// The same words as the phone app (src/lib/format.ts and the session screen).
enum Strings {
    static let sessions = "Sessions"
    static let noSessions = "No sessions yet"
    static let signIn = "Sign in on your phone"
    static let signInHint = "Open Arakun on your iPhone and pick a computer."
    static let update = "Update Arakun on your phone."
    static let offline = "Offline"
    static let reply = "Reply"
    static let stop = "Stop"
    static let stopConfirm = "Stop?"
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

    /// "Updated 5 min ago", once a snapshot is more than two minutes old.
    static func updated(minutes: Int) -> String {
        minutes < 60 ? "Updated \(minutes) min ago" : "Updated \(minutes / 60) h ago"
    }
}
