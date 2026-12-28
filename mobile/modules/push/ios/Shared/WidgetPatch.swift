// A notice applied to the list the iPhone's widgets draw, so a widget says a
// session needs you the moment the notice comes, with the app closed. The
// notification service extension runs no JavaScript, so this does in Swift
// what src/widgets/patch.ts does on Android. Both read
// test/watch/patch.json: change them together.
import Foundation

public enum WidgetPatch {
    /// The App Group the app, this extension and the widgets share
    /// (app.config.ts, modules/widgets, targets/widget name it too;
    /// modules/groups.test.ts holds them to one name).
    public static let group = "group.com.arakun.ios"
    /// Where the list is kept in the group's defaults, as JSON text.
    public static let key = "snapshot"

    /// The format's version (`WATCH_V`) and the most rows a list carries (`MAX_ROWS`).
    static let version = 1
    static let most = 30

    /// `list` with the notice's session as the notice says it is, at unix
    /// second `at`. Nil when the notice changes nothing here: no list yet,
    /// signed out, another version of the format, a kind this app does not
    /// know, or no session.
    public static func apply(to list: String?, notice n: PushNotice, at: Int) -> String? {
        guard let list, let parsed = try? JSONSerialization.jsonObject(with: Data(list.utf8)),
              let out = apply(to: parsed, kind: n.kind, session: n.session, title: n.title, body: n.body, at: at),
              let data = try? JSONSerialization.data(withJSONObject: out)
        else { return nil }
        return String(decoding: data, as: UTF8.self)
    }

    static func apply(to list: Any, kind: String, session: String, title: String, body: String, at: Int) -> [String: Any]? {
        guard var out = list as? [String: Any], out["v"] as? Int == version, out["computer"] is String,
              let status = status(kind), !session.isEmpty
        else { return nil }
        let rows = out["sessions"] as? [[String: Any]] ?? []
        let old = rows.first { $0["id"] as? String == session }
        var row: [String: Any] = ["id": session, "status": status, "updated": at]
        let kept = old?["title"] as? String ?? ""
        row["title"] = !title.isEmpty ? title : !kept.isEmpty ? kept : "Untitled session"
        if let project = old?["project"] as? String, !project.isEmpty { row["project"] = project }
        // What it asked is answered or replaced: the old words and the old request go.
        let asks = status == "needs_input" ? body : status == "error" ? "Stopped with an error" : ""
        if !asks.isEmpty { row["asks"] = asks }
        let all = [row] + rows.filter { $0["id"] as? String != session }
        // The list's order (format.ts `byRank`); the sort is stable, so equal rows stay as they were.
        let ordered = all.enumerated().sorted { a, b in
            let (ra, rb) = (rank(a.element), rank(b.element))
            if ra != rb { return ra < rb }
            let (ua, ub) = (a.element["updated"] as? Int ?? 0, b.element["updated"] as? Int ?? 0)
            return ua != ub ? ua > ub : a.offset < b.offset
        }
        out["sessions"] = Array(ordered.map(\.element).prefix(most))
        out["at"] = at
        return out
    }

    /// What a notice says of its session; a kind from a newer computer says nothing.
    private static func status(_ kind: String) -> String? {
        switch kind {
        case "input": "needs_input"
        case "error": "error"
        case "done": "idle"
        default: nil
        }
    }

    // What waits on you, then what runs, then the rest.
    private static func rank(_ row: [String: Any]) -> Int {
        switch row["status"] as? String {
        case "needs_input", "error": 0
        case "working": 1
        default: 2
        }
    }

    /// Applies the notice to the list kept in the App Group. True when the
    /// list changed, and the widgets should be redrawn.
    public static func apply(_ notice: PushNotice, at: Int = Int(Date().timeIntervalSince1970)) -> Bool {
        guard let store = UserDefaults(suiteName: group),
              let next = apply(to: store.string(forKey: key), notice: notice, at: at)
        else { return false }
        store.set(next, forKey: key)
        return true
    }
}
