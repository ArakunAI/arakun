import SwiftUI

// The empty, loading and error states of docs/design.md, the same on every
// surface.

/// A list or page with nothing in it yet: the raccoon, what is missing, how
/// to add one, and at most one button.
struct EmptyState: View {
    let mood: Mood
    let title: String
    let line: String
    var button: String?
    var enabled = true
    var action: () -> Void = {}

    var body: some View {
        VStack(spacing: 14) {
            Mascot(mood: mood, width: 110)
            Text(title).font(.geist(18, .semibold)).multilineTextAlignment(.center)
            Text(line)
                .font(.callout)
                .foregroundStyle(Color.textMuted)
                .multilineTextAlignment(.center)
            if let button {
                Button(button, action: action)
                    .buttonStyle(.outline)
                    .disabled(!enabled)
                    .padding(.top, 4)
            }
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 48)
    }
}

/// Something being read: nothing for the first 400 ms, since most reads end
/// by then and a flash of spinner reads as a glitch; then a small spinner and
/// what is read, as a verb.
struct LoadingRow: View {
    let text: String
    var detail: String?
    @State private var shown = false

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            if shown {
                ProgressView().controlSize(.small).tint(Color.textMuted)
                VStack(alignment: .leading, spacing: 2) {
                    Text(text).font(.callout).foregroundStyle(Color.textMuted)
                    if let detail { Text(detail).font(.small).foregroundStyle(Color.textSubtle) }
                }
            }
        }
        .frame(maxWidth: .infinity, minHeight: Tokens.Size.touch, alignment: .leading)
        .accessibilityElement(children: .combine)
        .task {
            guard (try? await Task.sleep(for: .milliseconds(400))) != nil else { return }
            shown = true
        }
    }
}

/// What failed in plain words, why in one line when it is known, and the next
/// step as a button.
struct ErrorState: View {
    let title: String
    var why: String?
    let retry: () -> Void

    var body: some View {
        VStack(spacing: 14) {
            Mascot(mood: .error, width: 110)
            Text(title).font(.geist(18, .semibold)).multilineTextAlignment(.center)
            if let why {
                Text(why)
                    .font(.callout)
                    .foregroundStyle(Color.textMuted)
                    .multilineTextAlignment(.center)
            }
            Button("Try again", action: retry).buttonStyle(.outline).padding(.top, 4)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 48)
    }
}
