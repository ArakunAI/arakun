import Foundation
import WatchConnectivity
import WidgetKit

/// The watch's end of WatchConnectivity. The phone pushes the snapshot and
/// the open session as its application context (modules/watch, WatchLink.swift);
/// commands go as messages, which wake the iOS app, and come back with its reply.
@MainActor
final class Phone: NSObject, ObservableObject {
    @Published private(set) var snapshot: WatchSnapshot?
    @Published private(set) var session: WatchSession?
    /// The phone speaks another version of the format.
    @Published private(set) var needsUpdate = false
    /// Whether the last command got an answer from the phone.
    @Published private(set) var reachable = true

    /// One for the app's life, made at launch: WatchConnectivity must be up
    /// when the system starts the app in the background to hand it a snapshot.
    static let shared = Phone()

    private let kept = Kept.shared
    /// The session on screen: only its updates are shown.
    private var watching: String?

    private override init() {
        super.init()
        snapshot = kept.snapshot()
        guard WCSession.isSupported() else { return }
        WCSession.default.delegate = self
        WCSession.default.activate()
    }

    /// Sends `command` to the phone and waits for its reply.
    func send(_ command: WatchCommand) async -> WatchReply {
        let session = WCSession.default
        // Not reachable: the phone is out of range, or the session is not up yet.
        guard session.activationState == .activated, session.isReachable else {
            reachable = false
            return WatchReply(ok: false, why: .offline)
        }
        let message = ["cmd": String(decoding: command.json(), as: UTF8.self)]
        // Nil when the message never got there; the phone's own "offline" means the computer.
        let answer = await withCheckedContinuation { (done: CheckedContinuation<WatchReply?, Never>) in
            session.sendMessage(message, replyHandler: { answer in
                let text = answer["reply"] as? String ?? ""
                done.resume(returning: WatchReply.read(Data(text.utf8)))
            }, errorHandler: { _ in
                done.resume(returning: nil)
            })
        }
        reachable = answer != nil
        let reply = answer ?? WatchReply(ok: false, why: .offline)
        if reply.why == .update { needsUpdate = true }
        return reply
    }

    func open(_ id: String) {
        watching = id
        if let kept = kept.session(), kept.id == id { session = kept } else { session = nil }
    }

    func close() {
        watching = nil
        session = nil
    }

    fileprivate func take(_ context: [String: Any]) {
        if let text = context["snapshot"] as? String {
            switch decode(WatchSnapshot.self, from: Data(text.utf8)) {
            case .value(let new):
                let s = keepingExtras(new, of: snapshot)
                // The widgets are redrawn for what they show, not for a list that only got newer.
                let before = WidgetModel(kept.snapshot()).key
                kept.save(s)
                snapshot = s.computer == nil ? nil : s
                if s.computer == nil { session = nil }
                if WidgetModel(s).key != before { WidgetCenter.shared.reloadAllTimelines() }
            case .update: needsUpdate = true
            case .bad: break
            }
        }
        if let text = context["session"] as? String {
            switch decode(WatchSession.self, from: Data(text.utf8)) {
            case .value(let s):
                kept.save(s)
                if s.id == watching { session = s }
            case .update: needsUpdate = true
            case .bad: break
            }
        }
    }
}

extension Phone: WCSessionDelegate {
    nonisolated func session(_ session: WCSession, activationDidCompleteWith state: WCSessionActivationState, error: Error?) {
        // What the phone sent while the app was closed.
        let context = session.receivedApplicationContext
        Task { @MainActor in self.take(context) }
    }

    nonisolated func session(_ session: WCSession, didReceiveApplicationContext context: [String: Any]) {
        Task { @MainActor in self.take(context) }
    }

    /// Sent at once while the watch app is on screen.
    nonisolated func session(_ session: WCSession, didReceiveMessage message: [String: Any]) {
        Task { @MainActor in self.take(message) }
    }

    /// Sent for the widgets, with the app closed (modules/watch, WatchLink.swift).
    nonisolated func session(_ session: WCSession, didReceiveUserInfo userInfo: [String: Any] = [:]) {
        Task { @MainActor in self.take(userInfo) }
    }
}
