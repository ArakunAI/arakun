import Foundation
import Testing

// The app's colors and corners come from Tokens.swift through Theme.swift, as
// the phone page's come from tokens.css (phone/src/styles/tokens.test.ts).
// This fails on one written by hand anywhere else in the app.

/// ios/, where the app's sources are.
private let iosDir = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    .deletingLastPathComponent()

/// The files that may write colors and corners: the generated tokens, and
/// the theme that reads them.
private let allowed = ["Arakun/Tokens.swift", "Arakun/Theme.swift"]

private let patterns = [
    // A color as a number: 0xRRGGBB or 0xRRGGBBAA.
    #"\b0x[0-9A-Fa-f]{6}(?:[0-9A-Fa-f]{2})?\b"#,
    // A color as a string: "#rrggbb". Not three digits: "#631" is a pull request.
    ##""#(?:[0-9A-Fa-f]{6}|[0-9A-Fa-f]{8})""##,
    // A color by its components.
    #"\b(?:UI)?Color\((?:red|white|hue|displayP3Red):|\bColor\(\.(?:sRGB|sRGBLinear|displayP3)\b|#colorLiteral"#,
    // A corner as a number; 0 is no corner.
    #"cornerRadius(?::\s*|\(\s*)(?!0(?![\d.]))\d[\d.]*"#,
]

/// Comments may name a color to say why; only code counts.
private func code(_ text: String) -> String {
    var s = text
    let block = try! NSRegularExpression(pattern: #"/\*[\s\S]*?\*/"#)
    for m in block.matches(in: s, range: NSRange(s.startIndex..., in: s)).reversed() {
        let r = Range(m.range, in: s)!
        s.replaceSubrange(r, with: String(s[r].filter { $0 == "\n" }))
    }
    return s.components(separatedBy: "\n")
        .map { $0.trimmingCharacters(in: .whitespaces).hasPrefix("//") ? "" : $0 }
        .joined(separator: "\n")
}

/// What is hand-written in one file, as "line: text".
private func lint(_ text: String) -> [String] {
    let regexes = patterns.map { try! NSRegularExpression(pattern: $0) }
    var out: [String] = []
    for (i, line) in code(text).components(separatedBy: "\n").enumerated() {
        for r in regexes {
            for m in r.matches(in: line, range: NSRange(line.startIndex..., in: line)) {
                out.append("\(i + 1): \((line as NSString).substring(with: m.range))")
            }
        }
    }
    return out
}

/// Every Swift file of the app and its notification extension, as a path under ios/.
private func appSources() -> [String] {
    var found: [String] = []
    for folder in ["Arakun", "Notifications"] {
        let root = iosDir.appending(path: folder)
        guard let walk = FileManager.default.enumerator(at: root, includingPropertiesForKeys: nil) else { continue }
        for case let url as URL in walk where url.pathExtension == "swift" {
            found.append(String(url.resolvingSymlinksInPath().path.dropFirst(iosDir.resolvingSymlinksInPath().path.count + 1)))
        }
    }
    return found.sorted()
}

struct TokenLintTests {
    @Test func catchesAHandWrittenColorOrCorner() {
        #expect(lint("let c = Color(red: 1, green: 0, blue: 0)\nlet u = UIColor(rgb: 0xF2F2F2, alpha: 1)") == [
            "1: Color(red:",
            "2: 0xF2F2F2",
        ])
        #expect(lint("RoundedRectangle(cornerRadius: 6)\nview.cornerRadius(3)") == ["1: cornerRadius: 6", "2: cornerRadius(3"])
        #expect(lint(##"let amber = Color(hex: "#FFB547")"##) == [##"1: "#FFB547""##])
        #expect(lint("RoundedRectangle(cornerRadius: Radius.card)\n.clipShape(.rect(cornerRadius: 0))\nlet mask = 0xFF") == [])
        #expect(lint("/// Amber text on white is 0x995C00.\n/* Color(red: */\nlet x = 1") == [])
    }

    @Test func onlyTheThemeWritesColorsAndCorners() throws {
        let files = appSources()
        // A walk that finds nothing would pass: make sure it sees the app.
        #expect(files.contains("Arakun/Views/InboxView.swift"))
        #expect(files.contains("Arakun/Theme.swift"))
        var found: [String] = []
        for f in files where !allowed.contains(f) {
            let text = try String(contentsOf: iosDir.appending(path: f), encoding: .utf8)
            found += lint(text).map { "\(f):\($0)" }
        }
        #expect(found == [])
    }
}
