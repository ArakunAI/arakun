import SwiftUI

/// A session's mark, as the phone draws it (docs/design.md "Status"): an amber
/// dot needs you, a red one failed, a blue ring pulses while it works, and a
/// done session has none. Hidden from VoiceOver: the row says the state.
struct StatusMark: View {
    let status: SessionStatus

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.isLuminanceReduced) private var wristDown
    @State private var dim = false

    private static let size: CGFloat = 8

    var body: some View {
        mark
            .frame(width: Self.size, height: Self.size)
            .accessibilityHidden(true)
    }

    @ViewBuilder private var mark: some View {
        switch status {
        case .needsInput: Circle().fill(Palette.accent)
        case .error: Circle().fill(Palette.error)
        case .idle: Color.clear
        case .working:
            // Nothing moves with Reduce Motion or with the wrist down.
            let still = reduceMotion || wristDown
            Circle()
                .strokeBorder(Palette.link, lineWidth: 1.5)
                .opacity(dim && !still ? 0.35 : 1)
                .animation(still ? nil : .easeInOut(duration: 0.6).repeatForever(autoreverses: true), value: dim)
                .onAppear { dim = true }
        }
    }
}
