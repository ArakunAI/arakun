import ArakunKit
import Foundation
import UserNotifications

/// A button pressed on a notice (Notifications/NotificationService.swift gave
/// it): the answer goes to the computer without opening the session, and the
/// notice then says how it went. iOS wakes the app for it, in the background
/// when it was not running, and gives it about 30 seconds.
enum NoticeAnswers {
    /// Leaves iOS some of its 30 seconds to update the notice.
    static let within: Duration = .seconds(22)

    static func answer(_ response: UNNotificationResponse, session: String, model: AppModel) async {
        let request = response.notification.request
        guard let raw = request.content.userInfo["ask"],
              let data = try? JSONSerialization.data(withJSONObject: raw),
              let json = JSON.parse(data), let ask = NoticeAsk(json)
        else { return }
        let typed = (response as? UNTextInputNotificationResponse)?.userText
        let outcome = await NoticeReply.send(session: session, ask: ask, action: response.actionIdentifier,
                                             typed: typed, model: model)
        await show(outcome, instead: request)
    }

    /// The notice goes once answered. Otherwise it says what happened, in
    /// place of the old one and without a sound.
    static func show(_ outcome: NoticeReply.Outcome, instead request: UNNotificationRequest) async {
        let center = UNUserNotificationCenter.current()
        guard let said = outcome.sentence else {
            return center.removeDeliveredNotifications(withIdentifiers: [request.identifier])
        }
        guard let content = request.content.mutableCopy() as? UNMutableNotificationContent else { return }
        var info = content.userInfo
        // What the computer said, kept once, so a second try doesn't stack sentences.
        let body = info["said"] as? String ?? content.body
        info["said"] = body
        if outcome.keepsButtons {
            content.body = "\(said)\n\(body)"
        } else {
            // Nothing left to answer: a tap still opens the session.
            info["ask"] = nil
            content.categoryIdentifier = ""
            content.body = said
        }
        content.userInfo = info
        content.sound = nil
        try? await center.add(UNNotificationRequest(identifier: request.identifier, content: content, trigger: nil))
    }
}

/// One answer from a notice, to whichever computer has the session. A notice
/// doesn't name its computer, so each one online is asked in turn, the one
/// opened last first, and only the one whose inbox lists the session gets
/// the answer. Each link has its own name to the relay, so the app's open
/// one stays up.
@MainActor
final class NoticeReply {
    enum Outcome: Sendable {
        /// The computer took it.
        case answered
        /// The request was answered already, or the session moved on.
        case gone
        /// It never left the phone.
        case notSent(String)
        /// It left, but no word came back.
        case unsure(String)

        var sentence: String? {
            switch self {
            case .answered: nil
            case .gone: "Already answered, or the session moved on."
            case .notSent(let why), .unsure(let why): why
            }
        }

        /// Whether the buttons stay to try again. An answer that did arrive
        /// is safe to repeat: its request is gone, and the computer says so.
        var keepsButtons: Bool {
            switch self {
            case .notSent, .unsure: true
            case .answered, .gone: false
            }
        }
    }

    /// How long a computer may take to show its inbox before the next is asked.
    static let findWithin: Duration = .seconds(10)

    static func send(session: String, ask: NoticeAsk, action: String, typed: String?,
                     model: AppModel) async -> Outcome {
        guard let message = ask.message(session: session, action: action, typed: typed) else {
            return .notSent("Not sent: the answer was empty.")
        }
        guard !AppModel.isDemoLaunch, let token = model.keeper.token else {
            return .notSent("Not sent: sign in to Arakun again.")
        }
        // The app's list may be hours old after a wake in the background; a
        // computer it shows offline may hold the session now.
        let machines = (try? await model.keeper.call { c, t in try await c.machines(session: t) })
            ?? model.machines
        let last = model.lastMachine
        let online = machines.filter(\.online)
        let order = online.filter { $0.label == last } + online.filter { $0.label != last }
        let deadline = ContinuousClock.now + NoticeAnswers.within
        for machine in order where ContinuousClock.now < deadline {
            let reply = NoticeReply(machine: machine, base: model.keeper.client.base, token: token,
                                    session: session, ask: ask, message: message)
            if let outcome = await reply.run(until: deadline) { return outcome }
        }
        return .notSent("Not sent: Arakun couldn't reach the computer with this session. Open the session to answer.")
    }

    private let machine: Machine
    private let base: URL
    private let token: SessionToken
    private let session: String
    private let ask: NoticeAsk
    private let message: [String: Any]
    private var link: RelayLink?
    private var timer: Task<Void, Never>?
    private var finish: CheckedContinuation<Outcome?, Never>?
    private var sent = false
    private var deadline: ContinuousClock.Instant = .now

    private init(machine: Machine, base: URL, token: SessionToken, session: String, ask: NoticeAsk,
                 message: [String: Any]) {
        self.machine = machine
        self.base = base
        self.token = token
        self.session = session
        self.ask = ask
        self.message = message
    }

    /// The outcome on this computer, or nil when it doesn't have the session
    /// (or didn't say in time) and the next one should be asked.
    private func run(until deadline: ContinuousClock.Instant) async -> Outcome? {
        self.deadline = deadline
        return await withCheckedContinuation { done in
            finish = done
            let l = RelayLink(machine: machine, base: base, session: token, page: RelayLink.newPage()) { [weak self] in
                self?.handle($0)
            }
            link = l
            wait(until: min(deadline, .now + Self.findWithin))
            l.start()
        }
    }

    private func wait(until when: ContinuousClock.Instant) {
        timer?.cancel()
        timer = Task { [weak self] in
            try? await Task.sleep(until: when, clock: .continuous)
            guard !Task.isCancelled, let self else { return }
            self.end(self.sent ? self.unsure : nil)
        }
    }

    private var unsure: Outcome {
        .unsure("\(machine.name) didn't confirm your answer. Open the session to check.")
    }

    private func handle(_ event: RelayLink.Event) {
        switch event {
        case .open:
            // The inbox comes on its own with every new link.
            break
        case .message(let data):
            guard let msg = JSON.parse(data) else { return }
            if !sent, let here = NoticeAsk.inbox(msg, lists: session) {
                guard here else { return end(nil) }
                link?.send(message)
                sent = true
                wait(until: deadline)
            } else if sent, let ok = ask.outcome(msg, session: session) {
                end(ok ? .answered : .gone)
            }
        case .computer(let online, _):
            if !online { end(sent ? unsure : nil) }
        case .closed:
            end(sent ? unsure : nil)
        }
    }

    private func end(_ outcome: Outcome?) {
        guard let done = finish else { return }
        finish = nil
        timer?.cancel()
        link?.close()
        link = nil
        done.resume(returning: outcome)
    }
}
