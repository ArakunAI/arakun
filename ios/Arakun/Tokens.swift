// Generated from design/tokens.json by tools/design-tokens.py; do not edit.
// Theme.swift is where views get their colors and type; it reads these.
import CoreGraphics

enum Tokens {
    struct Rgba {
        let hex: UInt32
        let alpha: CGFloat
    }

    struct TypeStyle {
        let size: CGFloat
        let line: CGFloat
        let weight: Int
    }

    enum Dark {
        static let background = Tokens.Rgba(hex: 0x0B0B0B, alpha: 1)
        static let sheet = Tokens.Rgba(hex: 0x131313, alpha: 1)
        static let raised = Tokens.Rgba(hex: 0x1A1A1A, alpha: 1)
        static let sunk = Tokens.Rgba(hex: 0x0E0E0E, alpha: 1)
        static let text = Tokens.Rgba(hex: 0xEBEBEB, alpha: 1)
        static let textMuted = Tokens.Rgba(hex: 0xEBEBEB, alpha: 0.8)
        static let textSubtle = Tokens.Rgba(hex: 0xEBEBEB, alpha: 0.6)
        static let textFaint = Tokens.Rgba(hex: 0xEBEBEB, alpha: 0.42)
        static let borderSubtle = Tokens.Rgba(hex: 0xEBEBEB, alpha: 0.08)
        static let border = Tokens.Rgba(hex: 0xEBEBEB, alpha: 0.13)
        static let borderStrong = Tokens.Rgba(hex: 0xEBEBEB, alpha: 0.2)
        static let fillRaised = Tokens.Rgba(hex: 0xEBEBEB, alpha: 0.04)
        static let fillHover = Tokens.Rgba(hex: 0xEBEBEB, alpha: 0.07)
        static let fillSelected = Tokens.Rgba(hex: 0xEBEBEB, alpha: 0.12)
        static let success = Tokens.Rgba(hex: 0x3FB950, alpha: 1)
        static let error = Tokens.Rgba(hex: 0xF85149, alpha: 1)
        static let attention = Tokens.Rgba(hex: 0xD29922, alpha: 1)
        static let link = Tokens.Rgba(hex: 0x86A6F2, alpha: 1)
        static let diffAdd = Tokens.Rgba(hex: 0x6EE7B7, alpha: 1)
        static let diffDel = Tokens.Rgba(hex: 0xFDA4AF, alpha: 1)
        static let diffAddBg = Tokens.Rgba(hex: 0x10B981, alpha: 0.15)
        static let diffDelBg = Tokens.Rgba(hex: 0xF43F5E, alpha: 0.15)
        static let accent = Tokens.Rgba(hex: 0xFFB547, alpha: 1)
        static let onAccent = Tokens.Rgba(hex: 0x0B0B0B, alpha: 1)
        static let accentInk = Tokens.Rgba(hex: 0xFFB547, alpha: 1)
        static let agentClaude = Tokens.Rgba(hex: 0xD97757, alpha: 1)
        static let scrim = Tokens.Rgba(hex: 0x000000, alpha: 0.55)
    }

    enum Light {
        static let background = Tokens.Rgba(hex: 0xFFFFFF, alpha: 1)
        static let sheet = Tokens.Rgba(hex: 0xFFFFFF, alpha: 1)
        static let raised = Tokens.Rgba(hex: 0xF9F9F9, alpha: 1)
        static let sunk = Tokens.Rgba(hex: 0xF5F5F5, alpha: 1)
        static let text = Tokens.Rgba(hex: 0x121212, alpha: 1)
        static let textMuted = Tokens.Rgba(hex: 0x121212, alpha: 0.96)
        static let textSubtle = Tokens.Rgba(hex: 0x121212, alpha: 0.72)
        static let textFaint = Tokens.Rgba(hex: 0x121212, alpha: 0.5)
        static let borderSubtle = Tokens.Rgba(hex: 0x121212, alpha: 0.08)
        static let border = Tokens.Rgba(hex: 0x121212, alpha: 0.13)
        static let borderStrong = Tokens.Rgba(hex: 0x121212, alpha: 0.2)
        static let fillRaised = Tokens.Rgba(hex: 0x121212, alpha: 0.04)
        static let fillHover = Tokens.Rgba(hex: 0x121212, alpha: 0.07)
        static let fillSelected = Tokens.Rgba(hex: 0x121212, alpha: 0.12)
        static let success = Tokens.Rgba(hex: 0x1A7F37, alpha: 1)
        static let error = Tokens.Rgba(hex: 0xCF222E, alpha: 1)
        static let attention = Tokens.Rgba(hex: 0x9A6700, alpha: 1)
        static let link = Tokens.Rgba(hex: 0x3B5FC0, alpha: 1)
        static let diffAdd = Tokens.Rgba(hex: 0x1A7F37, alpha: 1)
        static let diffDel = Tokens.Rgba(hex: 0xCF222E, alpha: 1)
        static let diffAddBg = Tokens.Rgba(hex: 0x2DA44E, alpha: 0.12)
        static let diffDelBg = Tokens.Rgba(hex: 0xCF222E, alpha: 0.12)
        static let accent = Tokens.Rgba(hex: 0xD47F00, alpha: 1)
        static let onAccent = Tokens.Rgba(hex: 0x121212, alpha: 1)
        static let accentInk = Tokens.Rgba(hex: 0x995C00, alpha: 1)
        static let agentClaude = Tokens.Rgba(hex: 0xD97757, alpha: 1)
        static let scrim = Tokens.Rgba(hex: 0x000000, alpha: 0.4)
    }

    /// The grays in place of Dark's and Light's when the system asks for more contrast.
    enum HighContrast {
        enum Dark {
            static let textMuted = Tokens.Rgba(hex: 0xEBEBEB, alpha: 0.9)
            static let textSubtle = Tokens.Rgba(hex: 0xEBEBEB, alpha: 0.8)
            static let textFaint = Tokens.Rgba(hex: 0xEBEBEB, alpha: 0.62)
            static let borderSubtle = Tokens.Rgba(hex: 0xEBEBEB, alpha: 0.24)
            static let border = Tokens.Rgba(hex: 0xEBEBEB, alpha: 0.5)
            static let borderStrong = Tokens.Rgba(hex: 0xEBEBEB, alpha: 0.66)
            static let fillRaised = Tokens.Rgba(hex: 0xEBEBEB, alpha: 0.06)
            static let fillHover = Tokens.Rgba(hex: 0xEBEBEB, alpha: 0.12)
            static let fillSelected = Tokens.Rgba(hex: 0xEBEBEB, alpha: 0.2)
        }
        enum Light {
            static let textMuted = Tokens.Rgba(hex: 0x121212, alpha: 1)
            static let textSubtle = Tokens.Rgba(hex: 0x121212, alpha: 0.96)
            static let textFaint = Tokens.Rgba(hex: 0x121212, alpha: 0.744)
            static let borderSubtle = Tokens.Rgba(hex: 0x121212, alpha: 0.24)
            static let border = Tokens.Rgba(hex: 0x121212, alpha: 0.5)
            static let borderStrong = Tokens.Rgba(hex: 0x121212, alpha: 0.66)
            static let fillRaised = Tokens.Rgba(hex: 0x121212, alpha: 0.06)
            static let fillHover = Tokens.Rgba(hex: 0x121212, alpha: 0.12)
            static let fillSelected = Tokens.Rgba(hex: 0x121212, alpha: 0.2)
        }
    }

    /// Which color each state takes, by name in Dark and Light.
    enum Status {
        static let working = "link"
        static let needsYou = "accent"
        static let success = "success"
        static let failed = "error"
        static let attention = "attention"
    }

    enum Family {
        static let sans = "Geist"
        static let mono = "Geist Mono"
    }

    enum Radius {
        static let sm: CGFloat = 4
        static let md: CGFloat = 8
        static let lg: CGFloat = 12
        static let xl: CGFloat = 16
        static let mSheet: CGFloat = 28
    }

    enum Space {
        static let xxs: CGFloat = 2
        static let xs: CGFloat = 4
        static let sm: CGFloat = 6
        static let md: CGFloat = 8
        static let lg: CGFloat = 12
        static let xl: CGFloat = 16
        static let xxl: CGFloat = 24
        static let xxxl: CGFloat = 32
    }

    enum Text {
        static let xs: CGFloat = 11
        static let sm: CGFloat = 12
        static let md: CGFloat = 13
        static let lg: CGFloat = 14
        static let title: CGFloat = 20
        static let mSub: CGFloat = 15
        static let mBody: CGFloat = 17
        static let mTitle: CGFloat = 22
        static let mLarge: CGFloat = 34
        static let pageBody: CGFloat = 16
        static let pageSection: CGFloat = 40
    }

    enum Size {
        static let iconButton: CGFloat = 24
        static let control: CGFloat = 26
        static let button: CGFloat = 28
        static let menuRow: CGFloat = 30
        static let input: CGFloat = 32
        static let toolbar: CGFloat = 36
        static let bar: CGFloat = 40
        static let touch: CGFloat = 44
    }

    enum Style {
        static let display = TypeStyle(size: 32, line: 38, weight: 600)
        static let title = TypeStyle(size: 20, line: 26, weight: 600)
        static let subtitle = TypeStyle(size: 16, line: 22, weight: 600)
        static let heading = TypeStyle(size: 14, line: 20, weight: 600)
        static let body = TypeStyle(size: 13, line: 18, weight: 400)
        static let label = TypeStyle(size: 12, line: 16, weight: 500)
        static let caption = TypeStyle(size: 11, line: 14, weight: 400)
        static let overline = TypeStyle(size: 11, line: 14, weight: 500)
        static let mono = TypeStyle(size: 12, line: 18, weight: 400)
    }

    /// Durations in seconds.
    enum Motion {
        static let hover: Double = 0.09
        static let fast: Double = 0.14
        static let hoverOut: Double = 0.15
        static let base: Double = 0.22
        static let slow: Double = 0.28
        static let hold: Double = 0.7
        static let pulse: Double = 1.2
    }
}
