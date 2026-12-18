import Foundation
import Testing

@testable import WatchFormat

private func row(_ id: String, _ status: SessionStatus) -> WatchRow {
    WatchRow(id: id, title: id, project: nil, status: status, updated: nil, asks: nil)
}

private let snapshot = WatchSnapshot(v: 1, at: 1_000, computer: "studio", online: true, sessions: [row("a", .needsInput), row("b", .working)])
private let session = WatchSession(v: 1, id: "a", title: "a", status: .needsInput, entries: [WatchEntry(n: 1, kind: .agent, text: "Done.")], ask: nil, queue: 0)

/// A store of its own per test, so they run side by side.
private func fresh() -> Kept {
    let name = "watch-tests-\(UUID().uuidString)"
    return Kept(defaults: UserDefaults(suiteName: name)!)
}

struct KeptTests {
    @Test func keepsTheLastSnapshotAndItsWaitingCount() {
        let kept = fresh()
        kept.save(snapshot)
        #expect(kept.snapshot() == snapshot)
        #expect(kept.waiting == 1)
    }

    @Test func keepsTheOpenSession() {
        let kept = fresh()
        kept.save(snapshot)
        kept.save(session)
        #expect(kept.session() == session)
    }

    @Test func forgetsEverythingWhenThePhoneSignsOut() {
        let kept = fresh()
        kept.save(snapshot)
        kept.save(session)
        kept.save(WatchSnapshot(v: 1, at: 2_000, computer: nil, online: false, sessions: []))
        #expect(kept.snapshot() == nil)
        #expect(kept.session() == nil)
        #expect(kept.waiting == 0)
    }

    @Test func saysNothingOfAFreshSnapshot() {
        #expect(freshness(snapshot, now: 1_119) == nil)
    }

    @Test func saysHowOldAStaleSnapshotIs() {
        #expect(freshness(snapshot, now: 1_000 + 5 * 60) == "Updated 5 min ago")
        #expect(freshness(snapshot, now: 1_000 + 3 * 3600) == "Updated 3 h ago")
    }

    @Test func saysOfflineWhileTheComputerIsAway() {
        let away = WatchSnapshot(v: 1, at: 1_000, computer: "studio", online: false, sessions: [])
        #expect(freshness(away, now: 1_000) == "Offline")
    }
}
