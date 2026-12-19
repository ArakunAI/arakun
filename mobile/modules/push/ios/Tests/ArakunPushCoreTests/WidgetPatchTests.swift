import Foundation
import Testing

@testable import ArakunPushCore

/// mobile/test/watch/patch.json, which src/widgets/patch.test.ts reads too.
private func readCases() throws -> [[String: Any]] {
    let file = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        .appendingPathComponent("test/watch/patch.json")
    return try JSONSerialization.jsonObject(with: Data(contentsOf: file)) as! [[String: Any]]
}

struct WidgetPatchTests {
    @Test func doesWhatTheJavaScriptDoesForEveryCase() throws {
        let cases = try readCases()
        #expect(cases.count >= 8)
        for c in cases {
            let name = c["name"] as! String
            let notice = c["notice"] as! [String: String]
            let got = WidgetPatch.apply(to: c["snapshot"]!, kind: notice["kind"]!, session: notice["session"]!,
                                        title: notice["title"]!, body: notice["body"]!, at: c["at"] as! Int)
            if let want = c["want"] as? NSDictionary {
                #expect(got.map { $0 as NSDictionary } == want, "\(name)")
            } else {
                #expect(got == nil, "\(name)")
            }
        }
    }

    @Test func readsAndWritesTheListAsText() throws {
        let c = try readCases()[0]
        let text = String(decoding: try JSONSerialization.data(withJSONObject: c["snapshot"]!), as: UTF8.self)
        let n = c["notice"] as! [String: String]
        let notice = try #require(PushNotice(json: Data(#"{"kind":"\#(n["kind"]!)","session":"\#(n["session"]!)","title":"\#(n["title"]!)","body":"\#(n["body"]!)"}"#.utf8)))
        let out = try #require(WidgetPatch.apply(to: text, notice: notice, at: c["at"] as! Int))
        let read = try JSONSerialization.jsonObject(with: Data(out.utf8)) as! NSDictionary
        #expect(read == c["want"] as! NSDictionary)
    }

    @Test func leavesAloneWhatIsNoList() throws {
        let notice = try #require(PushNotice(json: Data(#"{"kind":"input","session":"s1","title":"t","body":"b"}"#.utf8)))
        #expect(WidgetPatch.apply(to: nil, notice: notice, at: 1) == nil)
        #expect(WidgetPatch.apply(to: "{nope", notice: notice, at: 1) == nil)
        #expect(WidgetPatch.apply(to: "[]", notice: notice, at: 1) == nil)
    }

    @Test func keepsAtMostThirtyRows() {
        let rows = (0..<30).map { ["id": "w\($0)", "title": "t", "status": "working", "updated": $0] as [String: Any] }
        let list: [String: Any] = ["v": 1, "at": 1, "computer": "studio", "online": true, "sessions": rows]
        let out = WidgetPatch.apply(to: list, kind: "input", session: "new", title: "New", body: "?", at: 100)
        let got = out?["sessions"] as? [[String: Any]]
        #expect(got?.count == 30)
        #expect(got?.first?["id"] as? String == "new")
    }
}
