import SwiftUI

/// The computer's sessions, waiting ones first, as the phone ordered them.
struct SessionsView: View {
    @EnvironmentObject private var phone: Phone
    @Environment(\.scenePhase) private var phase

    /// How often the watch asks again while on screen, which keeps the phone's link to the computer up (src/watch/bridge.ts `IDLE_MS`).
    private static let askEvery: Duration = .seconds(30)

    var body: some View {
        NavigationStack {
            content
                .navigationTitle(phone.snapshot?.computer ?? Strings.sessions)
                .navigationDestination(for: WatchRow.self) { row in
                    SessionView(row: row)
                }
        }
        .task(id: phase) {
            while phase == .active, !Task.isCancelled {
                _ = await phone.send(.list)
                try? await Task.sleep(for: Self.askEvery)
            }
        }
    }

    @ViewBuilder private var content: some View {
        if phone.needsUpdate {
            Message(title: Strings.update, hint: nil)
        } else if let snapshot = phone.snapshot {
            List {
                if let line = freshness(snapshot, now: Int(Date().timeIntervalSince1970)) {
                    Text(line)
                        .font(.footnote)
                        .foregroundStyle(Palette.textSubtle)
                        .listRowBackground(Color.clear)
                }
                if snapshot.sessions.isEmpty {
                    Text(Strings.noSessions).foregroundStyle(Palette.textSubtle)
                }
                ForEach(snapshot.sessions) { row in
                    NavigationLink(value: row) { SessionRow(row: row) }
                }
            }
        } else {
            Message(title: Strings.signIn, hint: Strings.signInHint)
        }
    }
}

private struct SessionRow: View {
    let row: WatchRow

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Circle()
                .fill(Palette.status(row.status))
                .frame(width: 8, height: 8)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(row.title.isEmpty ? Strings.untitled : row.title)
                    .lineLimit(2)
                if let asks = row.asks {
                    Text(asks).font(.footnote).foregroundStyle(Palette.attention).lineLimit(2)
                } else if let project = row.project {
                    Text(project).font(.footnote).foregroundStyle(Palette.textSubtle).lineLimit(1)
                }
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityValue(Strings.status(row.status))
    }
}

/// A screen with only something to say.
struct Message: View {
    let title: String
    let hint: String?

    var body: some View {
        VStack(spacing: 6) {
            Text(title).font(.headline).multilineTextAlignment(.center)
            if let hint { Text(hint).font(.footnote).foregroundStyle(Palette.textSubtle).multilineTextAlignment(.center) }
        }
        .padding()
    }
}
