import ExpoModulesCore

/// The watch's commands as `command` events, and the way back (modules/watch/index.ts).
public class ArakunWatchModule: Module {
    public func definition() -> ModuleDefinition {
        Name("ArakunWatch")

        Events("command")

        OnStartObserving("command") {
            WatchLink.shared.listen { [weak self] id, json in
                self?.sendEvent("command", ["id": id, "json": json])
            }
        }

        OnStopObserving("command") {
            WatchLink.shared.listen(nil)
        }

        Function("reply") { (id: String, json: String) in
            WatchLink.shared.reply(id: id, json: json)
        }

        Function("post") { (kind: String, json: String) in
            WatchLink.shared.post(kind: kind, json: json)
        }

        Function("complication") { (json: String) in
            WatchLink.shared.complication(json: json)
        }
    }
}
