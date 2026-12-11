import ExpoModulesCore
import Foundation
import PostHog
import posthog_react_native_plugin

/// What of a crash report leaves the phone, for the ones the native SDK sends
/// itself (a native crash, found at the next launch): JavaScript's `before_send`
/// never sees those. The same fields and rules as `clean` in
/// src/telemetry/crashReports.ts; change both together.
public enum CrashFilter {
    static let kept: Set<String> = [
        "$exception_list", "$exception_level", "$exception_source", "$exception_fingerprint",
        "$debug_images",
        "$lib", "$lib_version",
        "$app_name", "$app_version", "$app_build",
        "$os_name", "$os_version",
        "$device_type", "$device_model", "$device_manufacturer",
        "$process_person_profile", "$geoip_disable",
    ]
    static let keptInException: Set<String> = ["type", "value", "module", "mechanism", "stacktrace", "thread_id"]
    static let mostMessage = 300

    // In this order: a link holds paths and tokens of its own.
    private static let rules: [(String, String)] = [
        (#"[A-Za-z][A-Za-z0-9+.-]*://[^\s"'<>]+"#, "<url>"),
        (#"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)+"#, "<email>"),
        (#"(~|\.{1,2})?/[^\s:"'<>]+"#, "<path>"),
        (#"[A-Za-z0-9_+=-]{24,}"#, "<secret>"),
    ]

    public static func scrub(_ message: String) -> String {
        var s = message
        for (pattern, mark) in rules {
            s = s.replacingOccurrences(of: pattern, with: mark, options: .regularExpression)
        }
        return s.count > mostMessage ? String(s.prefix(mostMessage)) + "…" : s
    }

    public static func clean(_ properties: [String: Any]) -> [String: Any] {
        var out = properties.filter { kept.contains($0.key) }
        if let list = out["$exception_list"] as? [[String: Any]] {
            out["$exception_list"] = list.map { e in
                var e = e.filter { keptInException.contains($0.key) }
                if let v = e["value"] as? String { e["value"] = scrub(v) }
                return e
            }
        }
        return out
    }
}

/// Adds the filter before React Native starts, so it also sees the crash
/// reported from the last launch. Only crashes go; anything else the native
/// SDK would send is dropped.
public class CrashFilterDelegate: ExpoAppDelegateSubscriber {
    public func application(_ application: UIApplication,
                            didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        PosthogReactNativePlugin.addBeforeSend { event in
            guard event.event == "$exception" else { return nil }
            event.properties = CrashFilter.clean(event.properties)
            return event
        }
        return true
    }
}
