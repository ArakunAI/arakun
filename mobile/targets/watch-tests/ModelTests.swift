import Foundation
import Testing

@testable import WatchFormat

private let now = 1_765_900_000

private func row(_ id: String, _ status: SessionStatus, project: String? = nil, updated: Int? = nil, asks: String? = nil) -> WatchRow {
    WatchRow(id: id, title: id, project: project, status: status, updated: updated, asks: asks)
}

private func session(ask: WatchAsk?) -> WatchSession {
    WatchSession(v: 1, id: "s1", title: "t", status: .needsInput, entries: [], ask: ask, queue: 0)
}

struct ModelTests {
    @Test func splitsTheListIntoWhatWaitsWhatRunsAndTheRest() {
        let g = groups([row("a", .needsInput), row("b", .error), row("c", .working), row("d", .idle)])
        #expect(g.needs.map(\.id) == ["a", "b"])
        #expect(g.working.map(\.id) == ["c"])
        #expect(g.done.map(\.id) == ["d"])
        #expect(groups([]).isEmpty)
    }

    @Test func saysWhatAWaitingRowAsks() {
        #expect(line(row("a", .needsInput, project: "web", asks: "Run: npm test"), now: now) == .asks("Run: npm test"))
        #expect(line(row("a", .needsInput), now: now) == .asks("Needs you"))
    }

    @Test func saysWhyAFailedRowStopped() {
        #expect(line(row("a", .error, asks: "Stopped with an error"), now: now) == .failed("Stopped with an error"))
        #expect(line(row("a", .error), now: now) == .failed("Failed"))
    }

    @Test func saysAQuietRowsProjectAndAge() {
        #expect(line(row("a", .working, project: "web", updated: now - 120), now: now) == .quiet("web · 2 min"))
        #expect(line(row("a", .idle, updated: now - 7200), now: now) == .quiet("2 h"))
        #expect(line(row("a", .idle, project: "core"), now: now) == .quiet("core"))
        #expect(line(row("a", .idle), now: now) == nil)
    }

    @Test func saysAnAgeInTheLargestUnitThatFits() {
        #expect(age(-5) == "now")
        #expect(age(59) == "now")
        #expect(age(60) == "1 min")
        #expect(age(3599) == "59 min")
        #expect(age(3600) == "1 h")
        #expect(age(86_400 * 3) == "3 d")
    }

    @Test func namesAPlaceWithItsEnvironment() {
        #expect(title(WatchPlace(path: "/w/web", project: "web", env: nil)) == "web")
        #expect(title(WatchPlace(path: "/w/x", project: "web", env: "fix-login")) == "web · fix-login")
    }

    @Test func picksTheOptionThatAllowsOnceAsTheMainButton() {
        let options = [WatchOption(id: "no", label: "Deny", kind: "deny"), WatchOption(id: "yes", label: "Allow", kind: "allow")]
        #expect(mainOption(WatchAsk(kind: .permission, call: "t1", text: "Run: x", options: options))?.id == "yes")
        // A question's options have no kind, and none of them is the main one.
        let choices = [WatchOption(id: "a", label: "a"), WatchOption(id: "b", label: "b")]
        #expect(mainOption(WatchAsk(kind: .question, call: "q1", text: "Which?", options: choices)) == nil)
        #expect(mainOption(WatchAsk(kind: .permission, call: "t1", text: "Run: x", options: [options[0]])) == nil)
    }

    @Test func sendsWordsAsAPromptOrAsTheAnswerToAQuestionThatTakesWords() {
        #expect(reply("  Continue \n", to: session(ask: nil)) == .send("s1", text: "Continue"))
        #expect(reply("staging", to: session(ask: WatchAsk(kind: .reply, call: "q1", text: "Which?", options: nil))) == .answerWords("s1", call: "q1", text: "staging"))
        // A permission is answered by its buttons: words beside it are a prompt.
        #expect(reply("wait", to: session(ask: WatchAsk(kind: .permission, call: "t1", text: "Run: x", options: nil))) == .send("s1", text: "wait"))
        #expect(reply("   ", to: session(ask: nil)) == nil)
    }

    @Test func saysNothingAboveAListThatIsCurrent() {
        let s = WatchSnapshot(at: now - 60, computer: "studio", online: true, sessions: [])
        #expect(notice(s, reachable: true, now: now) == nil)
    }

    @Test func saysHowOldAListIsAndWhy() {
        let old = WatchSnapshot(at: now - 12 * 60, computer: "studio", online: true, sessions: [])
        #expect(notice(old, reachable: true, now: now) == "Updated 12 min ago")
        #expect(notice(old, reachable: false, now: now) == "Couldn't reach your phone. Updated 12 min ago")
        let away = WatchSnapshot(at: now, computer: "studio", online: false, sessions: [])
        #expect(notice(away, reachable: true, now: now) == "studio is offline")
        #expect(notice(away, reachable: false, now: now) == "Couldn't reach your phone.")
    }

    @Test func keepsThePlacesAndComputersWhenAListForTheWidgetsComes() {
        let place = WatchPlace(path: "/w/web", project: "web", env: nil)
        let full = WatchSnapshot(at: now, computer: "studio", online: true, sessions: [], label: "studio-7f3a", places: [place], computers: nil)
        let list = WatchSnapshot(at: now + 60, computer: "studio", online: true, sessions: [row("a", .needsInput)])
        let kept = keepingExtras(list, of: full)
        #expect(kept.label == "studio-7f3a")
        #expect(kept.places == [place])
        #expect(kept.sessions.map(\.id) == ["a"])
        #expect(kept.at == now + 60)
        // Another computer's list, or the first one, stands as it came.
        let other = WatchSnapshot(at: now, computer: "macbook", online: true, sessions: [])
        #expect(keepingExtras(other, of: full) == other)
        #expect(keepingExtras(list, of: nil) == list)
        #expect(keepingExtras(full, of: list) == full)
    }

    @Test func triesAgainOnlyWhatNeverArrived() {
        #expect(canRetry(.offline))
        #expect(!canRetry(.gone))
        #expect(!canRetry(.taken))
    }
}
