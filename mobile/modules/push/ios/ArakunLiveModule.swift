import ActivityKit
import ExpoModulesCore
import UIKit

/// The Live Activity for JavaScript (modules/push/live.ts). What it shows is
/// always a sealed update, also when the app itself writes it, so it is opened
/// in one way only (Shared/LiveUpdate.swift).
public class ArakunLiveModule: Module {
    /// How long an update is news. The computer repeats one before that.
    static let fresh: TimeInterval = 30 * 60

    public func definition() -> ModuleDefinition {
        Name("ArakunLive")

        /// Whether the person lets Arakun show Live Activities, in the system's settings.
        Function("allowed") { ActivityAuthorizationInfo().areActivitiesEnabled }

        /// Starts one that shows `first`, and shows `then` after `seconds`, with
        /// the phone locked too: for the gallery, to see that an update opens there.
        AsyncFunction("tryOut") { (computer: String, first: String, then: String, seconds: Double) in
            let states = try [first, then].map(Self.state)
            await Self.endAll()
            let activity = try Activity.request(attributes: ArakunLiveAttributes(computer: computer), content: Self.content(states[0]))
            // iOS stops the app soon after the phone locks; this keeps it for the wait.
            let task = await UIApplication.shared.beginBackgroundTask()
            Task {
                try? await Task.sleep(for: .seconds(seconds))
                await activity.update(Self.content(states[1]))
                await UIApplication.shared.endBackgroundTask(task)
            }
        }

        AsyncFunction("end") { await Self.endAll() }
    }

    private static func state(_ update: String) throws -> ArakunLiveAttributes.ContentState {
        guard let keys = LiveKeyStore().loadOrMake() else { throw NoKeys() }
        return .init(e: Base64URL.encode(try WebPush.seal(Data(update.utf8), keys: keys)))
    }

    private static func content(_ state: ArakunLiveAttributes.ContentState) -> ActivityContent<ArakunLiveAttributes.ContentState> {
        ActivityContent(state: state, staleDate: Date(timeIntervalSinceNow: fresh))
    }

    private static func endAll() async {
        for activity in Activity<ArakunLiveAttributes>.activities { await activity.end(nil, dismissalPolicy: .immediate) }
    }
}

private struct NoKeys: LocalizedError {
    var errorDescription: String? { "The Live Activity's keys could not be kept." }
}
