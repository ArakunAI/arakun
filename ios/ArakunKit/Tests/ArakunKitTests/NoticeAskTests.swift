import Foundation
import Testing
@testable import ArakunKit

private func json(_ s: String) -> JSON { JSON.parse(Data(s.utf8))! }

private let permission = #"""
{"kind":"input","session":"s1","title":"Fix the relay","body":"Needs permission: cargo test",
 "ask":{"type":"permission","tool_call_id":"t1","options":[
   {"id":"yes","name":"Allow","kind":"allow_once"},{"id":"no","name":"Deny","kind":"reject_once"}]}}
"""#

struct NoticeAskTests {
    @Test func aPermissionNoticeGivesAButtonPerOption() throws {
        let n = try #require(PushNotice(json: Data(permission.utf8)))
        let ask = try #require(n.ask)
        #expect(ask == .permission(toolCallID: "t1", options: [
            .init(id: "yes", name: "Allow", kind: "allow_once"),
            .init(id: "no", name: "Deny", kind: "reject_once"),
        ]))
        // Allowing needs the phone unlocked; denying does not.
        #expect(ask.actions == [
            .init(id: "option:yes", title: "Allow", unlock: true, destructive: false, typed: false),
            .init(id: "option:no", title: "Deny", unlock: false, destructive: true, typed: false),
        ])
        let msg = try #require(ask.message(session: "s1", action: "option:yes"))
        #expect(msg["type"] as? String == "permission")
        #expect(msg["session"] as? String == "s1")
        #expect(msg["option"] as? String == "yes")
        #expect(msg["tool_call_id"] as? String == "t1")
        #expect(ask.message(session: "s1", action: "option:maybe") == nil)
        #expect(ask.message(session: "s1", action: "reply", typed: "yes") == nil)
    }

    @Test func aQuestionWithChoicesGivesAButtonPerChoice() throws {
        let ask = try #require(NoticeAsk(json(#"{"type":"question","tool_call_id":"t2","choices":["Postgres","SQLite"]}"#)))
        #expect(ask.actions.map(\.id) == ["choice:0", "choice:1"])
        #expect(ask.actions.map(\.title) == ["Postgres", "SQLite"])
        #expect(!ask.actions.contains { $0.unlock || $0.typed })
        let msg = try #require(ask.message(session: "s1", action: "choice:1"))
        #expect(msg["type"] as? String == "answer")
        #expect(msg["answers"] as? [String] == ["SQLite"])
        #expect(msg["tool_call_id"] as? String == "t2")
        #expect(ask.message(session: "s1", action: "choice:2") == nil)
    }

    @Test func aQuestionWithoutChoicesTakesATypedReply() throws {
        let ask = try #require(NoticeAsk(json(#"{"type":"question","tool_call_id":"t3","choices":[]}"#)))
        #expect(ask.actions == [.init(id: "reply", title: "Reply", unlock: false, destructive: false, typed: true)])
        let msg = try #require(ask.message(session: "s1", action: "reply", typed: "  use the staging one \n"))
        #expect(msg["answers"] as? [String] == ["use the staging one"])
        // Nothing typed answers nothing.
        #expect(ask.message(session: "s1", action: "reply", typed: "   ") == nil)
        #expect(ask.message(session: "s1", action: "reply") == nil)
    }

    @Test func whatTheAppCantAnswerGivesNoButtons() {
        // No request named, an unknown type, no options or too many.
        #expect(NoticeAsk(json(#"{"type":"permission","options":[{"id":"a","name":"A","kind":"allow_once"}]}"#)) == nil)
        #expect(NoticeAsk(json(#"{"type":"survey","tool_call_id":"t"}"#)) == nil)
        #expect(NoticeAsk(json(#"{"type":"permission","tool_call_id":"t","options":[]}"#)) == nil)
        #expect(NoticeAsk(json(#"{"type":"question","tool_call_id":"t","choices":["a","b","c","d"]}"#)) == nil)
        // Only an `input` notice is answered, and an older one has no `ask`.
        let done = #"{"kind":"done","session":"s1","ask":{"type":"question","tool_call_id":"t","choices":[]}}"#
        #expect(PushNotice(json: Data(done.utf8))?.ask == nil)
        #expect(PushNotice(json: Data(#"{"kind":"input","session":"s1"}"#.utf8))?.ask == nil)
    }

    @Test func anAskSurvivesTheTripThroughTheShownNotice() throws {
        let ask = try #require(PushNotice(json: Data(permission.utf8))?.ask)
        let data = try JSONSerialization.data(withJSONObject: ask.json)
        #expect(NoticeAsk(try #require(JSON.parse(data))) == ask)
    }

    @Test func theSameButtonsShareACategory() throws {
        let a = try #require(NoticeAsk(json(#"{"type":"question","tool_call_id":"t1","choices":["A","B"]}"#)))
        let b = try #require(NoticeAsk(json(#"{"type":"question","tool_call_id":"t2","choices":["A","B"]}"#)))
        let c = try #require(NoticeAsk(json(#"{"type":"question","tool_call_id":"t1","choices":["A","C"]}"#)))
        #expect(a.category == b.category)
        #expect(a.category != c.category)
        #expect(a.category.hasPrefix(NoticeAsk.categoryPrefix))
    }

    @Test func readsWhetherTheAnswerReachedItsRequest() throws {
        let ask = NoticeAsk.question(toolCallID: "t2", choices: [])
        #expect(ask.outcome(json(#"{"type":"answered","id":"s1","tool_call_id":"t2","ok":true}"#), session: "s1") == true)
        #expect(ask.outcome(json(#"{"type":"answered","id":"s1","tool_call_id":"t2","ok":false}"#), session: "s1") == false)
        // Another request, another session, or another message: not this one's.
        #expect(ask.outcome(json(#"{"type":"answered","id":"s1","tool_call_id":"t9","ok":true}"#), session: "s1") == nil)
        #expect(ask.outcome(json(#"{"type":"answered","id":"s2","tool_call_id":"t2","ok":true}"#), session: "s1") == nil)
        #expect(ask.outcome(json(#"{"type":"inbox","sessions":[]}"#), session: "s1") == nil)
    }

    @Test func theInboxSaysWhichComputerHasTheSession() {
        let inbox = json(#"{"type":"inbox","host":"mac","sessions":[{"id":"s1"},{"id":"s2"}],"places":[]}"#)
        #expect(NoticeAsk.inbox(inbox, lists: "s2") == true)
        #expect(NoticeAsk.inbox(inbox, lists: "s3") == false)
        #expect(NoticeAsk.inbox(json(#"{"type":"usage"}"#), lists: "s1") == nil)
    }
}
