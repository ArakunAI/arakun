import ExpoModulesCore
import UIKit
import WatchConnectivity

/// The phone's end of WatchConnectivity. A command from the watch wakes the
/// app in the background; it waits here, with the handler that answers it,
/// until JavaScript listens.
final class WatchLink: NSObject, WCSessionDelegate {
    static let shared = WatchLink()

    /// The watch gives up after 25 s; a command not answered by then is answered for it.
    private static let replyWithin: TimeInterval = 28

    private let lock = NSLock()
    private var waiting: [(id: String, json: String)] = []
    private var replies: [String: ([String: Any]) -> Void] = [:]
    private var tasks: [String: UIBackgroundTaskIdentifier] = [:]
    private var deliver: ((String, String) -> Void)?
    /// The application context the watch reads on launch: the latest of each kind.
    private var context: [String: Any] = [:]

    func activate() {
        guard WCSession.isSupported() else { return }
        WCSession.default.delegate = self
        WCSession.default.activate()
    }

    /// Hands commands to `fn` from now on, the waiting ones first; nil stops.
    func listen(_ fn: ((String, String) -> Void)?) {
        lock.lock()
        deliver = fn
        let now = fn == nil ? [] : waiting
        if fn != nil { waiting.removeAll() }
        lock.unlock()
        for c in now { fn?(c.id, c.json) }
    }

    func reply(id: String, json: String) {
        lock.lock()
        let handler = replies.removeValue(forKey: id)
        let task = tasks.removeValue(forKey: id)
        lock.unlock()
        handler?(["reply": json])
        if let task { DispatchQueue.main.async { UIApplication.shared.endBackgroundTask(task) } }
    }

    func post(kind: String, json: String) {
        let session = WCSession.default
        guard WCSession.isSupported(), session.activationState == .activated, session.isPaired, session.isWatchAppInstalled else { return }
        lock.lock()
        context[kind] = json
        let all = context
        lock.unlock()
        try? session.updateApplicationContext(all)
        if session.isReachable { session.sendMessage([kind: json], replyHandler: nil) }
    }

    /// Wakes the watch app with the snapshot, so its widgets follow while it is
    /// closed. The system allows 50 such wakes a day for a complication on the
    /// face; JavaScript asks only when what the widgets show changed
    /// (src/watch/start.ts).
    func complication(json: String) {
        let session = WCSession.default
        guard WCSession.isSupported(), session.activationState == .activated, session.isPaired, session.isWatchAppInstalled else { return }
        let info = ["snapshot": json]
        if session.isComplicationEnabled, session.remainingComplicationUserInfoTransfers > 0 {
            session.transferCurrentComplicationUserInfo(info)
            return
        }
        // No complication on the face, or the day's wakes are spent: it waits
        // for the system to deliver it. Only the newest is worth delivering.
        for old in session.outstandingUserInfoTransfers { old.cancel() }
        session.transferUserInfo(info)
    }

    func session(_ session: WCSession, didReceiveMessage message: [String: Any], replyHandler: @escaping ([String: Any]) -> Void) {
        guard let json = message["cmd"] as? String else {
            replyHandler(["reply": #"{"ok":false,"why":"bad"}"#])
            return
        }
        let id = UUID().uuidString
        DispatchQueue.main.async {
            // Keeps the app running while JavaScript reaches the computer.
            let task = UIApplication.shared.beginBackgroundTask { self.reply(id: id, json: #"{"ok":false,"why":"offline"}"#) }
            self.lock.lock()
            self.tasks[id] = task
            self.lock.unlock()
        }
        lock.lock()
        replies[id] = replyHandler
        let fn = deliver
        if fn == nil { waiting.append((id, json)) }
        lock.unlock()
        fn?(id, json)
        DispatchQueue.main.asyncAfter(deadline: .now() + Self.replyWithin) {
            self.reply(id: id, json: #"{"ok":false,"why":"offline"}"#)
        }
    }

    func session(_ session: WCSession, activationDidCompleteWith state: WCSessionActivationState, error: Error?) {}
    func sessionDidBecomeInactive(_ session: WCSession) {}
    /// Another watch was paired: start again with it.
    func sessionDidDeactivate(_ session: WCSession) { session.activate() }
}

/// Starts WatchConnectivity at launch, so a command that woke the app is heard.
public class WatchLinkDelegate: ExpoAppDelegateSubscriber {
    public func application(_ application: UIApplication,
                            didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        WatchLink.shared.activate()
        return true
    }
}
