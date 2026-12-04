import SwiftUI
import UIKit

// Every view takes its colors, type and corners from here. The values come
// from Tokens.swift, which tools/design-tokens.py writes from
// design/tokens.json, so the app matches the desktop and the phone page.

extension Color {
    /// A token's dark and light value, by the system's appearance. With
    /// Increase Contrast on (SwiftUI's `colorSchemeContrast` is `.increased`),
    /// a gray takes its value from `Tokens.HighContrast` instead.
    private static func token(_ dark: Tokens.Rgba, _ light: Tokens.Rgba,
                              highDark: Tokens.Rgba? = nil, highLight: Tokens.Rgba? = nil) -> Color {
        Color(UIColor { traits in
            let isDark = traits.userInterfaceStyle == .dark
            var c = isDark ? dark : light
            if traits.accessibilityContrast == .high, let high = isDark ? highDark : highLight {
                c = high
            }
            return UIColor(rgb: c.hex, alpha: c.alpha)
        })
    }

    /// The page background.
    static let ground = token(Tokens.Dark.background, Tokens.Light.background)
    /// Cards and menus.
    static let raised = token(Tokens.Dark.raised, Tokens.Light.raised)
    /// Wells and code.
    static let deep = token(Tokens.Dark.sunk, Tokens.Light.sunk)
    /// Rules between rows, and card outlines.
    static let line = token(Tokens.Dark.borderSubtle, Tokens.Light.borderSubtle,
                            highDark: Tokens.HighContrast.Dark.borderSubtle,
                            highLight: Tokens.HighContrast.Light.borderSubtle)
    /// Inputs and controls that must be seen at a glance.
    static let lineStrong = token(Tokens.Dark.border, Tokens.Light.border,
                                  highDark: Tokens.HighContrast.Dark.border,
                                  highLight: Tokens.HighContrast.Light.border)
    /// A pressed or picked row.
    static let fillSelected = token(Tokens.Dark.fillSelected, Tokens.Light.fillSelected,
                                    highDark: Tokens.HighContrast.Dark.fillSelected,
                                    highLight: Tokens.HighContrast.Light.fillSelected)
    static let text = token(Tokens.Dark.text, Tokens.Light.text)
    /// Body text that is not the point of the row.
    static let textMuted = token(Tokens.Dark.textMuted, Tokens.Light.textMuted,
                                 highDark: Tokens.HighContrast.Dark.textMuted,
                                 highLight: Tokens.HighContrast.Light.textMuted)
    /// Labels, hints and placeholders.
    static let textSubtle = token(Tokens.Dark.textSubtle, Tokens.Light.textSubtle,
                                  highDark: Tokens.HighContrast.Dark.textSubtle,
                                  highLight: Tokens.HighContrast.Light.textSubtle)
    /// Ages, counts and marks that only need to be seen.
    static let textFaint = token(Tokens.Dark.textFaint, Tokens.Light.textFaint,
                                 highDark: Tokens.HighContrast.Dark.textFaint,
                                 highLight: Tokens.HighContrast.Light.textFaint)
    /// The one accent, as a fill or a mark.
    static let amber = token(Tokens.Dark.accent, Tokens.Light.accent)
    /// Amber as text or a thin line: darker on white so it stays readable.
    static let amberInk = token(Tokens.Dark.accentInk, Tokens.Light.accentInk)
    /// Text on an amber fill.
    static let onAmber = token(Tokens.Dark.onAccent, Tokens.Light.onAccent)
    static let link = token(Tokens.Dark.link, Tokens.Light.link)
    /// The raccoon's amber, the same on every ground as the brand's marks
    /// draw it: the dark theme's accent.
    static let mascotAmber = token(Tokens.Dark.accent, Tokens.Dark.accent)
    /// The raccoon's paper fur and its ink, the same on every ground. They
    /// are the mascot's own colors (assets/brand), not interface tokens.
    static let fur = Color(UIColor(rgb: 0xF1EFE8, alpha: 1))
    static let furInk = Color(UIColor(rgb: 0x151515, alpha: 1))

    // Status: state only, always with a word beside it. Which color each
    // state takes is in Tokens.Status.
    static let success = token(Tokens.Dark.success, Tokens.Light.success)
    static let failure = token(Tokens.Dark.error, Tokens.Light.error)
    static let attention = token(Tokens.Dark.attention, Tokens.Light.attention)
}

extension UIColor {
    convenience init(rgb: UInt32, alpha: CGFloat) {
        self.init(red: CGFloat((rgb >> 16) & 0xFF) / 255, green: CGFloat((rgb >> 8) & 0xFF) / 255,
                  blue: CGFloat(rgb & 0xFF) / 255, alpha: alpha)
    }
}

extension Font {
    enum GeistWeight: String {
        case regular = "Regular", medium = "Medium", semibold = "SemiBold"
    }

    /// Geist, for everything people read. Scales with Dynamic Type.
    static func geist(_ size: CGFloat, _ weight: GeistWeight = .regular, relativeTo style: TextStyle = .body) -> Font {
        .custom("Geist-\(weight.rawValue)", size: size, relativeTo: style)
    }

    /// Geist Mono, for commands, paths and eyebrows.
    static func mono(_ size: CGFloat, _ weight: GeistWeight = .regular, relativeTo style: TextStyle = .body) -> Font {
        .custom("GeistMono-\(weight == .semibold ? "Medium" : weight.rawValue)", size: size, relativeTo: style)
    }

    static let body16 = geist(Tokens.Text.pageBody)
    static let callout = geist(Tokens.Text.mSub)
    static let small = geist(Tokens.Text.md, relativeTo: .footnote)
    static let caption12 = geist(Tokens.Text.sm, relativeTo: .caption)
    static let code = mono(Tokens.Style.mono.size, relativeTo: .footnote)
    /// A top-level page's title, the size of the system's large title.
    static let pageTitle = geist(Tokens.Text.mLarge, .semibold, relativeTo: .largeTitle)
}

/// Corners: chips, buttons and inputs, cards, dialogs and floating buttons.
enum Radius {
    static let chip = Tokens.Radius.sm
    static let control = Tokens.Radius.md
    static let card = Tokens.Radius.lg
    static let dialog = Tokens.Radius.xl
}

/// One of the brand's line icons (assets/icons), drawn in the color around it.
struct Icon: View {
    let name: String
    var size: CGFloat = 18

    init(_ name: String, size: CGFloat = 18) {
        self.name = name
        self.size = size
    }

    var body: some View {
        Image("Icons/\(name)")
            .resizable()
            .renderingMode(.template)
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }
}

/// The uppercase mono label over a group: faint, tracked +8%.
struct Eyebrow: View {
    let text: String
    var color: Color = .textFaint

    init(_ text: String, color: Color = .textFaint) {
        self.text = text
        self.color = color
    }

    var body: some View {
        Text(text.uppercased())
            .font(.mono(Tokens.Text.xs, .medium, relativeTo: .caption2))
            .tracking(Tokens.Text.xs * 0.08)
            .foregroundStyle(color)
    }
}

/// The one primary action of a view: an amber fill with ink text.
struct PrimaryButtonStyle: ButtonStyle {
    /// As tall as an outline button, for a row of them.
    var compact = false
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.geist(compact ? 15 : 16, .semibold))
            .foregroundStyle(Color.onAmber)
            .padding(.horizontal, compact ? 14 : 18)
            .frame(minHeight: compact ? 40 : 48)
            .background(RoundedRectangle(cornerRadius: Radius.control).fill(Color.amber))
            .opacity(enabled ? (configuration.isPressed ? 0.85 : 1) : 0.4)
    }
}

/// Everything else that is a button: an outline on the ground.
struct OutlineButtonStyle: ButtonStyle {
    var tone: Color = .text
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.geist(15, .medium))
            .foregroundStyle(tone)
            .padding(.horizontal, 14)
            .frame(minHeight: 40)
            .background(RoundedRectangle(cornerRadius: Radius.control).fill(configuration.isPressed ? Color.fillSelected : Color.raised))
            .overlay(RoundedRectangle(cornerRadius: Radius.control).strokeBorder(Color.lineStrong))
            .opacity(enabled ? 1 : 0.4)
    }
}

extension ButtonStyle where Self == PrimaryButtonStyle {
    static var primary: PrimaryButtonStyle { PrimaryButtonStyle() }
    static var primaryCompact: PrimaryButtonStyle { PrimaryButtonStyle(compact: true) }
}

extension ButtonStyle where Self == OutlineButtonStyle {
    static var outline: OutlineButtonStyle { OutlineButtonStyle() }
    static func outline(_ tone: Color) -> OutlineButtonStyle { OutlineButtonStyle(tone: tone) }
}

/// A card on the ground: raised, with a hairline.
struct CardBackground: ViewModifier {
    var fill: Color = .raised
    var stroke: Color = .line

    func body(content: Content) -> some View {
        content
            .background(RoundedRectangle(cornerRadius: Radius.card).fill(fill))
            .overlay(RoundedRectangle(cornerRadius: Radius.card).strokeBorder(stroke))
    }
}

extension View {
    func card(fill: Color = .raised, stroke: Color = .line) -> some View {
        modifier(CardBackground(fill: fill, stroke: stroke))
    }
}

/// Puts the brand's type into the system bars, which SwiftUI does not style.
@MainActor
enum Appearance {
    static func apply() {
        let nav = UINavigationBarAppearance()
        nav.configureWithOpaqueBackground()
        nav.backgroundColor = UIColor(Color.ground)
        nav.shadowColor = UIColor(Color.line)
        nav.titleTextAttributes = [
            .font: UIFont(name: "Geist-SemiBold", size: Tokens.Text.mBody) ?? .systemFont(ofSize: Tokens.Text.mBody, weight: .semibold),
            .foregroundColor: UIColor(Color.text),
        ]
        nav.largeTitleTextAttributes = [
            .font: UIFont(name: "Geist-SemiBold", size: Tokens.Text.mLarge) ?? .systemFont(ofSize: Tokens.Text.mLarge, weight: .semibold),
            .foregroundColor: UIColor(Color.text),
            .kern: -1.0,
        ]
        let back = UIBarButtonItemAppearance()
        back.normal.titleTextAttributes = [.font: UIFont(name: "Geist-Regular", size: Tokens.Text.mBody) ?? .systemFont(ofSize: Tokens.Text.mBody)]
        nav.backButtonAppearance = back
        nav.buttonAppearance = back
        UINavigationBar.appearance().standardAppearance = nav
        UINavigationBar.appearance().scrollEdgeAppearance = nav
        UINavigationBar.appearance().compactAppearance = nav
        UITextField.appearance().tintColor = UIColor(Color.amberInk)
    }
}
