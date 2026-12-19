import ExpoModulesCore
import WidgetKit

/// Keeps the list the widgets draw in the App Group they read, and asks the
/// system to redraw them (modules/widgets/index.ts). It moves one string:
/// what the list says is JavaScript's (src/widgets).
public class ArakunWidgetsModule: Module {
    /// The App Group the app, the notification service extension and the
    /// widgets share (app.config.ts, modules/push WidgetPatch.swift and
    /// targets/widget name it too; modules/groups.test.ts holds them to one name).
    static let group = "group.com.arakun.ios"
    /// Where the list is kept in the group's defaults, as JSON text.
    static let key = "snapshot"

    public func definition() -> ModuleDefinition {
        Name("ArakunWidgets")

        Function("set") { (json: String) in
            guard let store = UserDefaults(suiteName: ArakunWidgetsModule.group) else { return }
            store.set(json, forKey: ArakunWidgetsModule.key)
            WidgetCenter.shared.reloadAllTimelines()
        }

        Function("get") { () -> String? in
            UserDefaults(suiteName: ArakunWidgetsModule.group)?.string(forKey: ArakunWidgetsModule.key)
        }
    }
}
