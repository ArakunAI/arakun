import Foundation
import Testing

@testable import WatchFormat

/// mobile/test/watch, which src/watch/format.test.ts reads too.
private let fixtures = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    .appendingPathComponent("test/watch")

private func fixture(_ name: String) throws -> Data {
    try Data(contentsOf: fixtures.appendingPathComponent(name))
}

struct FormatTests {
    @Test func readsTheSnapshot() throws {
        guard case .value(let s) = decode(WatchSnapshot.self, from: try fixture("snapshot.json")) else { Issue.record("not read"); return }
        #expect(s.computer == "studio")
        #expect(s.online)
        #expect(s.sessions.map(\.id) == ["s2", "s4", "s1", "s3"])
        #expect(s.sessions[0].status == .needsInput)
        #expect(s.sessions[0].asks == "Run: npm test")
        #expect(s.sessions[3].project == nil)
        #expect(s.waiting == 2)
    }

    @Test func readsTheSignedOutSnapshot() throws {
        guard case .value(let s) = decode(WatchSnapshot.self, from: try fixture("signed-out.json")) else { Issue.record("not read"); return }
        #expect(s.computer == nil)
        #expect(s.sessions == [])
    }

    @Test func readsTheSession() throws {
        guard case .value(let s) = decode(WatchSession.self, from: try fixture("session.json")) else { Issue.record("not read"); return }
        #expect(s.entries.map(\.kind) == [.user, .agent, .tool])
        #expect(s.entries.map(\.n) == [40, 41, 42])
        #expect(s.ask?.kind == .permission)
        #expect(s.ask?.call == "t1")
        #expect(s.ask?.options?.map(\.label) == ["Allow", "Deny"])
        #expect(s.queue == 0)
    }

    @Test func asksForAnUpdateOnAnotherVersion() {
        let json = #"{"v":2,"at":1,"computer":"x","online":true,"sessions":[],"more":"new"}"#
        guard case .update = decode(WatchSnapshot.self, from: Data(json.utf8)) else { Issue.record("not refused"); return }
    }

    @Test func refusesWhatIsNotTheFormat() {
        guard case .bad = decode(WatchSnapshot.self, from: Data("{nope".utf8)) else { Issue.record("not refused"); return }
        guard case .bad = decode(WatchSnapshot.self, from: Data(#"{"v":1}"#.utf8)) else { Issue.record("not refused"); return }
    }

    @Test func readsAStateOrKindFromALaterPhoneAsTheClosest() throws {
        let json = #"{"v":1,"id":"s","title":"t","status":"paused","entries":[{"n":1,"kind":"diagram","text":"x"}],"ask":{"kind":"vote","text":"?"},"queue":0}"#
        guard case .value(let s) = decode(WatchSession.self, from: Data(json.utf8)) else { Issue.record("not read"); return }
        #expect(s.status == .idle)
        #expect(s.entries[0].kind == .notice)
        #expect(s.ask?.kind == .phone)
    }

    /// Every command the watch sends is one the phone reads (format.ts `readCommand`).
    @Test func writesTheCommandsAsTheFixtureHasThem() throws {
        let want = try JSONSerialization.jsonObject(with: try fixture("commands.json")) as! [NSDictionary]
        let commands: [WatchCommand] = [
            .list, .open("s1"), .close("s1"), .send("s1", text: "Now run the linter too"),
            .answer("s1", call: "t1", option: "yes"), .answerWords("s1", call: "q2", text: "Use the staging database"), .stop("s1"),
        ]
        for (command, expected) in zip(commands, want) {
            let got = try JSONSerialization.jsonObject(with: command.json()) as! NSDictionary
            #expect(got == expected)
        }
    }

    @Test func readsEveryReply() throws {
        let replies = try JSONSerialization.jsonObject(with: try fixture("replies.json")) as! [Any]
        let read = try replies.map { try WatchReply.read(JSONSerialization.data(withJSONObject: $0)) }
        #expect(read.map(\.ok) == [true, false, false, false, false, false, true])
        #expect(read.map(\.why) == [nil, .offline, .gone, .taken, .update, .bad, nil])
    }

    @Test func takesAReplyThatIsNoneAsOffline() {
        #expect(WatchReply.read(Data("?".utf8)) == WatchReply(ok: false, why: .offline))
    }
}
