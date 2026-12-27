import Foundation
import UserNotifications
import WidgetKit

/// Reads a notice before iOS shows it. The account host sends APNs an alert
/// that says only "Open Arakun to see what changed.", with the computer's
/// encrypted notice in `e`. Decrypted with this phone's push keys, the
/// computer's own title and body replace it, grouped by session. When it
/// does not decrypt, the alert shows as it came.
///
/// A notice the computer says can be answered (`ask`) gets buttons, or a
/// reply field; the app sends what is pressed (src/push/answer.ts).
///
/// The notice also changes its session's row in the list the widgets draw
/// (Shared/WidgetPatch.swift), kept in the App Group the app shares.
///
/// Copied into the extension target by the app's config plugin
/// (modules/push/plugin), with the files in Shared/.
final class NotificationService: UNNotificationServiceExtension {
    override func didReceive(_ request: UNNotificationRequest,
                             withContentHandler contentHandler: @escaping (UNNotificationContent) -> Void) {
        guard let content = request.content.mutableCopy() as? UNMutableNotificationContent else {
            return contentHandler(request.content)
        }
        let group = Bundle.main.object(forInfoDictionaryKey: "ArakunKeychainGroup") as? String
        guard let e = content.userInfo["e"] as? String,
              let keys = PushKeyStore(accessGroup: group).load(),
              let notice = try? WebPush.open(e, keys: keys)
        else { return contentHandler(content) }
        // The Home and Lock Screen widgets say it too, without the app running.
        if WidgetPatch.apply(notice) { WidgetCenter.shared.reloadAllTimelines() }
        if !notice.title.isEmpty { content.title = notice.title }
        if !notice.body.isEmpty { content.body = notice.body }
        content.subtitle = notice.subtitle
        content.threadIdentifier = notice.session.isEmpty ? notice.environment : notice.session
        // Only what a tap or a button needs stays; the sealed notice goes.
        // expo-notifications gives JavaScript a remote notice's `body` as its data.
        var data: [String: Any] = ["kind": notice.kind]
        if notice.session.isEmpty { data["environment"] = notice.environment } else { data["session"] = notice.session }
        guard let ask = notice.ask else {
            content.userInfo = ["body": data]
            return contentHandler(content)
        }
        data["ask"] = ask.json
        content.userInfo = ["body": data]
        content.categoryIdentifier = ask.category
        let show = Show(content: content, handler: contentHandler)
        Task {
            show.run(buttons: await NoticeCategories.add(ask))
        }
    }
}

/// The finished notice and the handler that shows it, carried into the task
/// that registers its buttons. Nothing else touches the content after this,
/// and iOS takes the handler's one call from any thread.
private struct Show: @unchecked Sendable {
    let content: UNMutableNotificationContent
    let handler: (UNNotificationContent) -> Void

    /// Without its buttons the notice shows plain; a tap still opens the session.
    func run(buttons: Bool) {
        if !buttons { content.categoryIdentifier = "" }
        handler(content)
    }
}

/// The notification categories that hold a notice's buttons. iOS takes only
/// buttons registered before the notice shows, and these depend on what the
/// computer asks, so each set is registered here as it comes.
enum NoticeCategories {
    /// Plenty for the notices on screen at once. Permissions mostly share
    /// one set of buttons; questions bring their own.
    static let most = 24

    /// Tries for a moment when two notices write the set at once.
    static let tries = 4

    /// Whether the notice's buttons are registered. The set is read and
    /// written whole, so a notice arriving at the same time can write over
    /// this one's; reading it back shows that, and the write is tried again.
    static func add(_ ask: NoticeAsk) async -> Bool {
        let center = UNUserNotificationCenter.current()
        for _ in 0..<tries {
            var all = await center.notificationCategories()
            if all.contains(where: { $0.identifier == ask.category }) { return true }
            let ours = all.filter { $0.identifier.hasPrefix(NoticeAsk.categoryPrefix) }
            if ours.count >= most {
                // The system keeps no order; dropping any old set is the price of a bound.
                for old in ours.prefix(ours.count - most + 1) { all.remove(old) }
            }
            all.insert(UNNotificationCategory(identifier: ask.category, actions: ask.actions.map(action),
                                              intentIdentifiers: [], options: []))
            center.setNotificationCategories(all)
            // The set is written in the background; reading it back waits for
            // it, so the notice doesn't show before its buttons exist.
            if await center.notificationCategories().contains(where: { $0.identifier == ask.category }) {
                return true
            }
            try? await Task.sleep(for: .milliseconds(Int.random(in: 20...120)))
        }
        return false
    }

    static func action(_ a: NoticeAsk.Action) -> UNNotificationAction {
        var options: UNNotificationActionOptions = []
        if a.unlock { options.insert(.authenticationRequired) }
        if a.destructive { options.insert(.destructive) }
        if a.typed {
            return UNTextInputNotificationAction(identifier: a.id, title: a.title, options: options,
                                                 textInputButtonTitle: "Send", textInputPlaceholder: "Your answer")
        }
        return UNNotificationAction(identifier: a.id, title: a.title, options: options)
    }
}
