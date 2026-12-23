import Foundation
import Testing
@testable import ArakunPushCore

/// test/live/updates.json, which core/src/phone/live.rs reads too.
private let cases: [JSON] = {
    let file = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("../../../../../test/live/updates.json")
    return JSON.parse(try! Data(contentsOf: file))!.array
}()

private func update(_ json: String) -> LiveUpdate? { LiveUpdate(json: Data(json.utf8)) }

private func plain(_ j: JSON) -> Any {
    switch j {
    case .null: NSNull()
    case .bool(let b): b
    case .number(let n): Int(n)
    case .string(let s): s
    case .array(let a): a.map(plain)
    case .object(let o): o.mapValues(plain)
    }
}

struct LiveUpdateTests {
    @Test func saysWhatTheFixturesSay() throws {
        #expect(cases.count == 4)
        for c in cases {
            let u = try #require(LiveUpdate(json: JSONSerialization.data(withJSONObject: plain(c["update"]))), "\(c["name"].str)")
            #expect(u.name == c["want"]["name"].str, "\(c["name"].str)")
            #expect(u.line == c["want"]["line"].str, "\(c["name"].str)")
            #expect(u.more == c["want"]["more"].string, "\(c["name"].str)")
            #expect(u.took == c["want"]["took"].string, "\(c["name"].str)")
        }
    }

    @Test func theClockRunsOnlyWhileItWorks() throws {
        #expect(update(#"{"v":1,"id":"s","status":"working","since":100}"#)?.started == Date(timeIntervalSince1970: 100))
        #expect(update(#"{"v":1,"id":"s","status":"needs_input","since":100}"#)?.started == nil)
    }

    @Test func refusesAnotherVersionAndNoSession() {
        #expect(update(#"{"v":2,"id":"s","status":"working"}"#) == nil)
        #expect(update(#"{"v":1,"status":"working"}"#) == nil)
        #expect(update("no json") == nil)
        #expect(update(#"{"v":1,"id":"s","status":"later"}"#)?.status == .idle)
    }

    @Test func aLongTurnShowsItsHours() {
        #expect(update(#"{"v":1,"id":"s","status":"idle","since":0,"at":3723}"#)?.took == "1:02:03")
    }

    @Test func opensWhatWasSealedToItsKeysOnly() throws {
        let keys = PushKeys.generate()
        let e = Base64URL.encode(try WebPush.seal(Data(#"{"v":1,"id":"s1","status":"working"}"#.utf8), keys: keys))
        #expect(LiveUpdate.open(e, keys: keys)?.session == "s1")
        #expect(LiveUpdate.open(e, keys: .generate()) == nil)
        #expect(LiveUpdate.open(e, keys: nil) == nil)
        #expect(LiveUpdate.open("?", keys: keys) == nil)
    }

    @Test func keepsItsKeysUntilToldToForget() throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let store = LiveKeyStore(folder: folder)
        #expect(store.load() == nil)
        let keys = try #require(store.loadOrMake())
        #expect(store.loadOrMake() == keys)
        #expect(LiveKeyStore(folder: folder).load() == keys)
        store.forget()
        #expect(store.load() == nil)
        #expect(LiveKeyStore(folder: nil).loadOrMake() == nil)
    }
}
