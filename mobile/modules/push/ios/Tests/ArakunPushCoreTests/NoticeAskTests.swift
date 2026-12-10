import Foundation
import Testing
@testable import ArakunPushCore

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
    }

    @Test func aQuestionWithChoicesGivesAButtonPerChoice() throws {
        let ask = try #require(NoticeAsk(json(#"{"type":"question","tool_call_id":"t2","choices":["Postgres","SQLite"]}"#)))
        #expect(ask.actions.map(\.id) == ["choice:0", "choice:1"])
        #expect(ask.actions.map(\.title) == ["Postgres", "SQLite"])
        #expect(!ask.actions.contains { $0.unlock || $0.typed })
    }

    @Test func aQuestionWithoutChoicesTakesATypedReply() throws {
        let ask = try #require(NoticeAsk(json(#"{"type":"question","tool_call_id":"t3","choices":[]}"#)))
        #expect(ask.actions == [.init(id: "reply", title: "Reply", unlock: false, destructive: false, typed: true)])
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
}
