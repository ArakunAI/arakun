import Foundation
import Testing

@testable import WatchFormat

private let fixtures = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    .appendingPathComponent("test/watch")

private func json(_ name: String) throws -> String {
    try String(contentsOf: fixtures.appendingPathComponent(name), encoding: .utf8)
}

private func row(_ id: String, _ status: SessionStatus, asks: String? = nil) -> WatchRow {
    WatchRow(id: id, title: id, status: status, asks: asks)
}

private func model(_ rows: [WatchRow]) -> WidgetModel {
    WidgetModel(WatchSnapshot(at: 1_000, computer: "studio", online: true, sessions: rows))
}

struct WidgetModelTests {
    @Test func namesTheFirstSessionThatWaitsAndWhatItAsks() throws {
        let m = WidgetModel(json: try json("snapshot.json"))
        #expect(m.waiting == 2)
        #expect(m.working == 1)
        #expect(m.headline == "2 need you")
        #expect(m.title == "Fix the login redirect")
        #expect(m.detail == "Run: npm test")
        #expect(m.more == "+1 more needs you")
        #expect(m.inline == "2 sessions need you")
        #expect(m.url.absoluteString == "arakun://s/s2")
        #expect(m.relevance == 100)
        #expect(m.rows.map(\.id) == ["s2", "s4", "s1", "s3"])
        #expect(m.updated == Date(timeIntervalSince1970: 1_765_900_000))
    }

    @Test func saysNothingNeedsYouAndHowManyRun() {
        let m = model([row("a", .working), row("b", .idle)])
        #expect(m.headline == "Nothing needs you")
        #expect(m.title == "Nothing needs you")
        #expect(m.detail == "1 working")
        #expect(m.more == nil)
        #expect(m.inline == "1 working")
        #expect(m.url == WidgetModel.home)
        #expect(m.relevance == 10)
        #expect(model([]).detail == nil)
        #expect(model([]).inline == "Nothing needs you")
        #expect(model([]).relevance == 0)
    }

    @Test func countsOneSessionInTheSingular() {
        let m = model([row("a", .needsInput)])
        #expect(m.headline == "1 needs you")
        #expect(m.inline == "1 session needs you")
        #expect(m.detail == "Needs you")
        #expect(m.more == nil)
    }

    @Test func showsTheNumberThatWaitsOrElseTheNumberThatRuns() {
        #expect(model([row("a", .needsInput), row("b", .error), row("c", .working)]).count == 2)
        #expect(model([row("a", .needsInput), row("b", .error)]).countLabel == "need you")
        #expect(model([row("a", .needsInput)]).countLabel == "needs you")
        let running = model([row("a", .working), row("b", .working)])
        #expect(running.count == 2)
        #expect(running.countLabel == "working")
        #expect(model([]).count == 0)
        #expect(model([]).countLabel == "need you")
    }

    @Test func saysBesideARowWhatItAsksThatItFailedOrThatItRuns() {
        #expect(note(for: row("a", .needsInput, asks: "Run: x"))?.text == "Run: x")
        #expect(note(for: row("a", .needsInput))?.text == "Needs you")
        #expect(note(for: row("a", .needsInput))?.tone == .asks)
        #expect(note(for: row("a", .error, asks: "Stopped with an error"))?.text == "Failed")
        #expect(note(for: row("a", .error))?.tone == .failed)
        #expect(note(for: row("a", .working))?.text == "Working")
        #expect(note(for: row("a", .idle)) == nil)
    }

    @Test func asksToSignInWhenThePhoneIsSignedOut() throws {
        let m = WidgetModel(json: try json("signed-out.json"))
        #expect(m.signedOut)
        #expect(m.title == "Sign in on your phone")
        #expect(m.detail == nil)
        #expect(m.rows.isEmpty)
        #expect(m.url == WidgetModel.home)
    }

    @Test func readsNothingOrNonsenseAsSignedOut() {
        #expect(WidgetModel(json: nil).signedOut)
        #expect(WidgetModel(json: "{nope").signedOut)
        // Another version of the format: nothing this widget can draw.
        #expect(WidgetModel(json: #"{"v":2,"at":1,"computer":"x","online":true,"sessions":[]}"#).signedOut)
    }

    @Test func redrawsForWhatItShowsAndNotForTheTime() {
        let a = WidgetModel(WatchSnapshot(at: 1_000, computer: "studio", online: true, sessions: [row("a", .needsInput, asks: "Run: x")]))
        let later = WidgetModel(WatchSnapshot(at: 2_000, computer: "studio", online: true, sessions: [row("a", .needsInput, asks: "Run: x")]))
        let other = WidgetModel(WatchSnapshot(at: 1_000, computer: "studio", online: true, sessions: [row("a", .needsInput, asks: "Run: y")]))
        #expect(a.key == later.key)
        #expect(a.key != other.key)
        #expect(a.key != model([]).key)
    }

    @Test func readsTheSessionBackFromItsLink() throws {
        let url = try #require(WidgetModel.url(session: "s2"))
        #expect(WidgetModel.session(in: url) == "s2")
        #expect(WidgetModel.session(in: WidgetModel.home) == nil)
        #expect(WidgetModel.session(in: URL(string: "arakun://settings")!) == nil)
        #expect(WidgetModel.session(in: URL(string: "https://s/s2")!) == nil)
        #expect(WidgetModel.session(in: URL(string: "arakun://s/a/b")!) == nil)
    }
}
