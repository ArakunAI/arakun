import SwiftUI

/// A session to show: its id, and the title to head the screen with until it loads.
struct SessionRoute: Hashable {
    let id: String
    let title: String
}

/// The computer's sessions, grouped as the phone groups them.
struct SessionsView: View {
    @EnvironmentObject private var phone: Phone
    @Environment(\.scenePhase) private var phase

    @State private var path: [SessionRoute] = []
    @State private var startingNew = false
    @State private var pickingComputer = false
    /// Why an answer from the list did not go.
    @State private var problem: String?
    @State private var sent = 0
    @State private var failed = 0

    /// How often the watch asks again while on screen, which keeps the phone's link to the computer up (src/watch/bridge.ts `IDLE_MS`).
    private static let askEvery: Duration = .seconds(30)

    var body: some View {
        NavigationStack(path: $path) {
            content
                .navigationTitle(Strings.sessions)
                .navigationDestination(for: SessionRoute.self) { SessionView(route: $0) }
                .toolbar {
                    if canStart {
                        ToolbarItem(placement: .topBarLeading) {
                            // watchOS fills a toolbar button with the amber tint, so its icon takes the ink that shows on amber.
                            Button { startingNew = true } label: { Image(systemName: "plus").foregroundStyle(Palette.onAccent) }
                                .accessibilityLabel(Strings.newSession)
                        }
                    }
                }
        }
        .sheet(isPresented: $startingNew) {
            NewSessionView { id, title in path = [SessionRoute(id: id, title: title)] }
        }
        .sheet(isPresented: $pickingComputer) { ComputersView() }
        // A widget's link: the session it names, over whatever was open.
        .onOpenURL { url in
            guard let id = WidgetModel.session(in: url) else { return }
            startingNew = false
            pickingComputer = false
            path = [SessionRoute(id: id, title: phone.snapshot?.sessions.first { $0.id == id }?.title ?? "")]
        }
        .sensoryFeedback(.success, trigger: sent)
        .sensoryFeedback(.error, trigger: failed)
        .task(id: phase) {
            while phase == .active, !Task.isCancelled {
                _ = await phone.send(.list)
                try? await Task.sleep(for: Self.askEvery)
            }
        }
    }

    /// A phone or a computer from before new sessions sends no places.
    private var canStart: Bool { !(phone.snapshot?.places ?? []).isEmpty }

    @ViewBuilder private var content: some View {
        if phone.needsUpdate {
            Message(title: Strings.update)
        } else if let snapshot = phone.snapshot {
            list(snapshot)
        } else {
            Message(title: Strings.signIn, hint: Strings.signInHint, mascot: true)
        }
    }

    private func list(_ snapshot: WatchSnapshot) -> some View {
        let now = Int(Date().timeIntervalSince1970)
        let all = groups(snapshot.sessions)
        return List {
            if snapshot.label != nil {
                Button { pickingComputer = true } label: {
                    Label(snapshot.computer ?? Strings.computers, systemImage: "chevron.down")
                        .labelStyle(.titleAndIcon)
                        .font(.footnote.weight(.semibold))
                        .foregroundStyle(snapshot.online ? Palette.accent : Palette.textSubtle)
                }
                .buttonStyle(.plain)
                .listRowBackground(Color.clear)
                .accessibilityHint(Strings.computers)
            }
            if let line = notice(snapshot, reachable: phone.reachable, now: now) {
                Text(line).font(.footnote).foregroundStyle(Palette.accent).listRowBackground(Color.clear)
            }
            if let problem {
                Text(problem).font(.footnote).foregroundStyle(Palette.error).listRowBackground(Color.clear)
            }
            if all.isEmpty { empty(snapshot) }
            section(Strings.needsYou(all.needs.count), all.needs, now: now)
            section(Strings.working, all.working, now: now)
            section(Strings.done, all.done, now: now)
        }
        // The last list stays while the phone is away, faded: it may be old.
        .opacity(phone.reachable ? 1 : 0.6)
    }

    @ViewBuilder private func empty(_ snapshot: WatchSnapshot) -> some View {
        if snapshot.online {
            VStack(spacing: 6) {
                Text(Strings.noSessions).font(.headline)
                Text(Strings.noSessionsHint).font(.footnote).foregroundStyle(Palette.textSubtle)
                if canStart { Button(Strings.newSession) { startingNew = true }.buttonStyle(.borderedProminent).foregroundStyle(Palette.onAccent) }
            }
            .multilineTextAlignment(.center)
            .frame(maxWidth: .infinity)
            .listRowBackground(Color.clear)
        } else {
            Text(Strings.computerOfflineHint).font(.footnote).foregroundStyle(Palette.textSubtle).listRowBackground(Color.clear)
        }
    }

    @ViewBuilder private func section(_ title: String, _ rows: [WatchRow], now: Int) -> some View {
        if !rows.isEmpty {
            Section(title) {
                ForEach(rows) { row in
                    NavigationLink(value: SessionRoute(id: row.id, title: row.title)) { SessionRow(row: row, now: now) }
                        .swipeActions(edge: .trailing) {
                            // Only a permission can be answered without its session open.
                            if let call = row.call {
                                Button(Strings.allow) { answer(row, call: call, allow: true) }.tint(Palette.accent)
                                Button(Strings.deny, role: .destructive) { answer(row, call: call, allow: false) }
                            }
                        }
                }
            }
        }
    }

    private func answer(_ row: WatchRow, call: String, allow: Bool) {
        Task {
            let reply = await phone.send(.choose(row.id, call: call, allow: allow))
            problem = reply.ok ? nil : Strings.why(reply.why)
            if reply.ok { sent += 1 } else { failed += 1 }
        }
    }
}

private struct SessionRow: View {
    let row: WatchRow
    let now: Int

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            StatusMark(status: row.status)
            VStack(alignment: .leading, spacing: 2) {
                Text(row.title.isEmpty ? Strings.untitled : row.title).lineLimit(2)
                switch line(row, now: now) {
                case .asks(let text): Text(text).font(.footnote).foregroundStyle(Palette.accent).lineLimit(2)
                case .failed(let text): Text(text).font(.footnote).foregroundStyle(Palette.error).lineLimit(2)
                case .quiet(let text): Text(text).font(.footnote).foregroundStyle(Palette.textSubtle).lineLimit(1)
                case nil: EmptyView()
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
    var hint: String?
    /// The raccoon above the words: on the screen a new watch starts with.
    var mascot = false

    var body: some View {
        VStack(spacing: 6) {
            if mascot { Image("mascot").resizable().scaledToFit().frame(height: 56).accessibilityHidden(true) }
            Text(title).font(.headline).multilineTextAlignment(.center)
            if let hint { Text(hint).font(.footnote).foregroundStyle(Palette.textSubtle).multilineTextAlignment(.center) }
        }
        .padding()
    }
}
