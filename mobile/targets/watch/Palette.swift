import SwiftUI

/// design/tokens.json's dark colors, which expo-target.config.js makes color sets of.
enum Palette {
    static let background = Color("background")
    static let raised = Color("raised")
    static let text = Color("text")
    static let textSubtle = Color("textSubtle")
    static let textFaint = Color("textFaint")
    static let success = Color("success")
    static let error = Color("error")
    static let attention = Color("attention")
    static let accent = Color("accent")
    static let onAccent = Color("onAccent")

    /// The dot beside a session: the phone's colors for each state.
    static func status(_ s: SessionStatus) -> Color {
        switch s {
        case .working: return accent
        case .needsInput: return attention
        case .error: return error
        case .idle: return success
        }
    }
}
