import ActivityKit
import ExpoModulesCore
import UIKit

/// The Live Activity for JavaScript (modules/push/live.ts). What it shows is
/// always a sealed update, also when the app itself writes it, so it is opened
/// in one way only (Shared/LiveUpdate.swift). After the start the computer's
/// pushes change it, with the app closed too.
public class ArakunLiveModule: Module {
    /// How long an update is news. The computer repeats one before that.
    static let fresh: TimeInterval = 30 * 60

    @MainActor private var watching: [Task<Void, Never>] = []

    public func definition() -> ModuleDefinition {
        Name("ArakunLive")

        /// `onToken`: Apple gave the activity a push token, or a new one.
        /// `onSwiped`: the person took a running activity away.
        Events("onToken", "onSwiped")

        /// One that an earlier run of the app started is still this app's.
        OnCreate {
            Task { @MainActor in
                if let activity = Self.running { self.watch(activity) }
            }
        }

        /// Whether the person lets Arakun show Live Activities, in the system's settings.
        Function("allowed") { ActivityAuthorizationInfo().areActivitiesEnabled }

        /// The public half of the activity's keys, as a subscription carries it;
        /// nil when they could not be kept.
        Function("keys") { () -> [String: String]? in
            guard let keys = LiveKeyStore().loadOrMake() else { return nil }
            return ["p256dh": Base64URL.encode(keys.publicKey), "auth": Base64URL.encode(keys.auth)]
        }

        /// The running activity's computer, and its push token once Apple gave one.
        Function("current") { () -> [String: String]? in
            guard let activity = Self.running else { return nil }
            var now = ["computer": activity.attributes.computer]
            if let token = activity.pushToken { now["token"] = Self.hex(token) }
            return now
        }

        /// Starts one that shows `first`, in place of any other.
        AsyncFunction("start") { (computer: String, first: String) in
            let state = try Self.state(first)
            await self.endAll()
            let activity = try Activity.request(
                attributes: ArakunLiveAttributes(computer: computer), content: Self.content(state), pushType: .token)
            await self.watch(activity)
        }

        /// Signed out: ends it, and the keys go.
        AsyncFunction("forget") {
            await self.endAll()
            LiveKeyStore().forget()
        }

        /// Starts one that shows `first`, and shows `then` after `seconds`, with
        /// the phone locked too: for the gallery, to see that an update opens there.
        AsyncFunction("tryOut") { (computer: String, first: String, then: String, seconds: Double) in
            let states = try [first, then].map(Self.state)
            await self.endAll()
            let activity = try Activity.request(attributes: ArakunLiveAttributes(computer: computer), content: Self.content(states[0]))
            // iOS stops the app soon after the phone locks; this keeps it for the wait.
            let task = await UIApplication.shared.beginBackgroundTask()
            Task {
                try? await Task.sleep(for: .seconds(seconds))
                await activity.update(Self.content(states[1]))
                await UIApplication.shared.endBackgroundTask(task)
            }
        }

        AsyncFunction("end") { await self.endAll() }
    }

    private static func state(_ update: String) throws -> ArakunLiveAttributes.ContentState {
        guard let keys = LiveKeyStore().loadOrMake() else { throw NoKeys() }
        return .init(e: Base64URL.encode(try WebPush.seal(Data(update.utf8), keys: keys)))
    }

    private static func content(_ state: ArakunLiveAttributes.ContentState) -> ActivityContent<ArakunLiveAttributes.ContentState> {
        ActivityContent(state: state, staleDate: Date(timeIntervalSinceNow: fresh))
    }

    private static var running: Activity<ArakunLiveAttributes>? {
        Activity<ArakunLiveAttributes>.activities.first { $0.activityState == .active || $0.activityState == .stale }
    }

    private static func hex(_ token: Data) -> String { token.map { String(format: "%02x", $0) }.joined() }

    @MainActor private func watch(_ activity: Activity<ArakunLiveAttributes>) {
        watching.append(Task { [weak self] in
            for await token in activity.pushTokenUpdates { self?.sendEvent("onToken", ["token": Self.hex(token)]) }
        })
        watching.append(Task { [weak self] in
            // One that ended is dismissed by iOS later: only one still running was swiped away.
            var ended = false
            for await state in activity.activityStateUpdates {
                if state == .ended { ended = true }
                if state == .dismissed, !ended { self?.sendEvent("onSwiped") }
            }
        })
    }

    @MainActor private func endAll() async {
        watching.forEach { $0.cancel() }
        watching = []
        for activity in Activity<ArakunLiveAttributes>.activities { await activity.end(nil, dismissalPolicy: .immediate) }
    }
}

private struct NoKeys: LocalizedError {
    var errorDescription: String? { "The Live Activity's keys could not be kept." }
}
