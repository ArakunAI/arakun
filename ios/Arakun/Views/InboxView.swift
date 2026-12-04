import ArakunKit
import SwiftUI

/// Every session on the computer, the ones waiting for you first. The
/// computer's name is the title, the account sheet is at the top right and
/// New session is the + at the bottom right (docs/design.md, "Navigation on
/// mobile").
struct InboxView: View {
    @Environment(AppModel.self) private var model
    @State private var path: [String] = []
    @State private var starting = false
    @State private var query = ""
    @State private var account = false

    var body: some View {
        NavigationStack(path: $path) {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 28) {
                    header
                    ConnectionBanner()
                    NoticeBanners()
                    NotificationOffer()
                    let waiting = shown.filter { $0.status == .needsInput }
                    if !waiting.isEmpty {
                        group("Needs you", color: .amberInk, waiting, highlight: true)
                    }
                    ForEach(projects(shown.filter { $0.status != .needsInput }), id: \.0) { project, sessions in
                        group(project.isEmpty ? "Sessions" : project, color: .textFaint, sessions, highlight: false)
                    }
                    if model.isLinked && model.inbox.isEmpty {
                        EmptyState(mood: mood, title: "No sessions yet", line: "Start one and it shows up here.",
                                   button: "New session", enabled: canStart) { starting = true }
                    } else if !model.inbox.isEmpty && shown.isEmpty {
                        Text("No sessions match “\(query.trimmingCharacters(in: .whitespaces))”")
                            .font(.callout)
                            .foregroundStyle(Color.textMuted)
                            .multilineTextAlignment(.center)
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 48)
                    }
                }
                .padding(.horizontal, 16)
                // Room for the + button over the last row.
                .padding(.bottom, 96)
            }
            .background(Color.ground.ignoresSafeArea())
            .overlay(alignment: .bottomTrailing) { newSession }
            .searchable(text: $query, prompt: "Search sessions")
            .refreshable { model.refresh() }
            .navigationTitle("")
            .navigationBarTitleDisplayMode(.inline)
            .navigationDestination(for: String.self) { id in
                SessionView(id: id)
            }
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    AccountButton(login: model.me?.login) { account = true }
                }
            }
            .sheet(isPresented: $starting) {
                NewSessionView { id in
                    starting = false
                    path = [id]
                }
            }
            .sheet(isPresented: $account) { AccountSheet() }
            #if DEBUG
            .onAppear {
                if AppModel.isDemo, let id = UserDefaults.standard.string(forKey: "demoOpen") { path = [id] }
                if AppModel.isDemo, UserDefaults.standard.bool(forKey: "demoNew") { starting = true }
                let sheet = ["demoAccount", "demoLimits"].contains { UserDefaults.standard.bool(forKey: $0) }
                if AppModel.isDemo, sheet { account = true }
            }
            #endif
            .onAppear {
                // A notification tap picked this computer and its session together.
                if let id = model.session?.id, path.isEmpty { path = [id] }
            }
            .onChange(of: model.session?.id) { _, id in
                // A session started from the sheet opens on its own.
                if let id, path.last != id { path = [id] }
                // Another computer now: the session on screen was the old one's.
                if id == nil, !path.isEmpty { path = [] }
            }
            .alert("Arakun", isPresented: Binding(get: { model.notice != nil }, set: { if !$0 { model.notice = nil } })) {
                Button("OK", role: .cancel) {}
            } message: {
                Text(model.notice ?? "")
            }
        }
    }

    /// Off while no computer is connected, or it lists nowhere to start one.
    private var canStart: Bool { model.isLinked && !model.places.isEmpty }

    /// New session, within reach of the thumb.
    private var newSession: some View {
        Button { starting = true } label: {
            Image(systemName: "plus")
                .font(.system(size: 22, weight: .medium))
                .foregroundStyle(canStart ? Color.onAmber : Color.textFaint)
                .frame(width: 56, height: 56)
                .background(RoundedRectangle(cornerRadius: Radius.dialog).fill(canStart ? Color.amber : Color.raised))
                .overlay(RoundedRectangle(cornerRadius: Radius.dialog).strokeBorder(canStart ? Color.clear : Color.lineStrong))
        }
        .disabled(!canStart)
        .padding(.trailing, 20)
        .padding(.bottom, 12)
        .accessibilityLabel("New session")
    }

    /// The raccoon's mood for the whole computer: what most needs you wins.
    private var mood: Mood {
        if case .computerAway = model.connection { return .sleeping }
        if model.connection == .connecting { return .thinking }
        if model.inbox.contains(where: { $0.status == .needsInput }) { return .waiting }
        if model.inbox.contains(where: { $0.status == .working }) { return .working }
        return .idle
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 6) {
            title
            if !summary.isEmpty {
                Text(summary).font(.small).foregroundStyle(Color.textMuted)
            }
        }
        .padding(.top, 4)
    }

    private var name: String {
        if let m = model.machine, !m.name.isEmpty { return m.name }
        return model.host.isEmpty ? "Sessions" : model.host
    }

    /// The computer's name; with more than one, a tap switches computers.
    @ViewBuilder private var title: some View {
        let text = Text(name)
            .font(.pageTitle)
            .tracking(-1.0)
            .foregroundStyle(Color.text)
            .lineLimit(1)
            .truncationMode(.middle)
        if model.machines.count > 1 {
            Menu {
                ForEach(model.machines) { m in
                    Button {
                        if m.id != model.machine?.id { model.pick(m) }
                    } label: {
                        if m.id == model.machine?.id {
                            Label(m.name, systemImage: "checkmark")
                        } else {
                            Text(m.name)
                        }
                    }
                }
            } label: {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    text
                    Image(systemName: "chevron.down")
                        .font(.geist(Tokens.Text.mBody, .semibold, relativeTo: .title3))
                        .foregroundStyle(Color.textMuted)
                }
            }
            .accessibilityLabel(name)
            .accessibilityHint("Switches to another computer")
        } else {
            text.accessibilityAddTraits(.isHeader)
        }
    }

    private var summary: String {
        let needs = model.inbox.filter { $0.status == .needsInput }.count
        let working = model.inbox.filter { $0.status == .working }.count
        var parts: [String] = []
        if needs > 0 { parts.append("\(needs) need\(needs == 1 ? "s" : "") you") }
        if working > 0 { parts.append("\(working) working") }
        parts.append("\(model.inbox.count) in all")
        return model.inbox.isEmpty ? "" : parts.joined(separator: " · ")
    }

    private var shown: [InboxSession] {
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        guard !q.isEmpty else { return model.inbox }
        return model.inbox.filter { "\($0.title) \($0.project) \($0.env)".lowercased().contains(q) }
    }

    /// Sessions by project, in the order their newest one was touched.
    private func projects(_ list: [InboxSession]) -> [(String, [InboxSession])] {
        var order: [String] = []
        var by: [String: [InboxSession]] = [:]
        for s in list {
            if by[s.project] == nil { order.append(s.project) }
            by[s.project, default: []].append(s)
        }
        return order.map { ($0, by[$0]!) }
    }

    private func group(_ title: String, color: Color, _ sessions: [InboxSession], highlight: Bool) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Eyebrow(title, color: color)
                Spacer()
                Text("\(sessions.count)").font(.mono(11)).foregroundStyle(Color.textFaint)
            }
            .padding(.horizontal, 4)
            VStack(spacing: 0) {
                ForEach(Array(sessions.enumerated()), id: \.element.id) { i, s in
                    if i > 0 { Rectangle().fill(highlight ? Color.amber.opacity(0.2) : Color.line).frame(height: 1).padding(.leading, 16) }
                    NavigationLink(value: s.id) {
                        SessionRow(session: s, muted: model.isMuted(s.id))
                    }
                    .buttonStyle(RowStyle())
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: Radius.card))
            .card(stroke: highlight ? Color.amber.opacity(0.35) : .line)
        }
    }
}

/// The signed-in account's initial in a ring, at the top right: it opens the
/// account sheet.
struct AccountButton: View {
    let login: String?
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Group {
                if let first = login?.first {
                    Text(String(first).uppercased()).font(.geist(Tokens.Text.md, .semibold, relativeTo: .footnote))
                } else {
                    Image(systemName: "person").font(.system(size: 13, weight: .medium))
                }
            }
            .foregroundStyle(Color.text)
            .frame(width: 30, height: 30)
            .background(Circle().fill(Color.raised))
            .overlay(Circle().strokeBorder(Color.lineStrong))
            .frame(minWidth: Tokens.Size.touch, minHeight: Tokens.Size.touch)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Account")
    }
}

/// A row that dims while pressed, like a list cell.
private struct RowStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .contentShape(Rectangle())
            .background(configuration.isPressed ? Color.fillSelected : .clear)
    }
}

struct SessionRow: View {
    let session: InboxSession
    /// The computer sends no notices about it.
    var muted = false

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Text(session.title.isEmpty ? "New session" : session.title)
                    .font(.geist(16, .medium))
                    .foregroundStyle(Color.text)
                    .lineLimit(2)
                    .multilineTextAlignment(.leading)
                Spacer(minLength: 8)
                if muted {
                    Image(systemName: "bell.slash")
                        .resizable()
                        .scaledToFit()
                        .frame(width: 12, height: 12)
                        .foregroundStyle(Color.textFaint)
                        .accessibilityLabel("Muted")
                }
                // Redrawn each half minute, so an idle row's age keeps up.
                TimelineView(.periodic(from: .now, by: 30)) { _ in
                    Text(session.updated.shortAgo)
                        .font(.mono(11.5))
                        .foregroundStyle(Color.textFaint)
                }
            }
            if let asks = session.asks {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Icon("hand", size: 13).alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + 4 }
                    Text(asks).font(.code).lineLimit(2)
                }
                .foregroundStyle(Color.amberInk)
            }
            HStack(spacing: 10) {
                StatusChip(status: session.status)
                Text(session.agent).font(.small).foregroundStyle(Color.textMuted)
                if !session.env.isEmpty {
                    Text(session.env).font(.mono(11.5)).foregroundStyle(Color.textFaint).lineLimit(1).truncationMode(.middle)
                }
                Spacer(minLength: 0)
                Changes(added: session.added, removed: session.removed)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 14)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// Lines added and removed, in the status colors with their signs.
struct Changes: View {
    let added: Int
    let removed: Int

    var body: some View {
        if added + removed > 0 {
            HStack(spacing: 6) {
                Text("+" + String(added)).foregroundStyle(Color.success)
                Text("−" + String(removed)).foregroundStyle(Color.failure)
            }
            .font(.mono(11.5))
        }
    }
}

/// A session's state: its mark and its word, never the color alone.
struct StatusChip: View {
    let status: SessionStatus

    var body: some View {
        HStack(spacing: 6) {
            StatusMark(status: status)
            Text(status.word)
                .font(.mono(11, .medium))
                .foregroundStyle(status == .error ? Color.failure : Color.textSubtle)
        }
    }
}

/// The mark of a state, as on every surface: a slowly pulsing link-blue ring
/// while working, an amber dot when it needs you, a red dot when it failed,
/// and none when done. With Reduce Motion the ring stays still.
struct StatusMark: View {
    let status: SessionStatus
    @Environment(\.accessibilityReduceMotion) private var still

    var body: some View {
        Group {
            switch status {
            case .working:
                let ring = Circle().strokeBorder(Color.link, lineWidth: 1.5).frame(width: 8, height: 8)
                if still {
                    ring
                } else {
                    // Half of `motion.pulse` each way: one full pulse per period.
                    ring.phaseAnimator([1.0, 0.35]) { content, opacity in
                        content.opacity(opacity)
                    } animation: { _ in
                        .easeInOut(duration: Tokens.Motion.pulse / 2)
                    }
                }
            case .needsInput:
                Circle().fill(Color.amber).frame(width: 7, height: 7)
            case .error:
                Circle().fill(Color.failure).frame(width: 7, height: 7)
            case .idle:
                EmptyView()
            }
        }
        .accessibilityHidden(true)
    }
}

/// How the link to the computer is doing, when it is not simply up.
struct ConnectionBanner: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        switch model.connection {
        case .connected, .idle:
            EmptyView()
        case .connecting:
            LoadingRow(text: "Reaching \(model.host.isEmpty ? "your computer" : model.host)",
                       detail: "Arakun must be running on the computer, signed in to the same account.")
        case .computerAway(let since):
            line(icon: "computer", Self.offline(since),
                 detail: "What is shown is from then. The app reconnects when the computer is back.", tone: .textMuted)
        case .limited(let which, _):
            // Said here once, for as long as it holds: an alert at every try
            // would come back for hours.
            line(icon: "alert-circle", Self.limit(which), detail: Self.limitDetail(which), tone: .textMuted, retry: true)
        }
    }

    /// "Offline since 9:41", with the day when it was not today.
    private static func offline(_ since: Date?) -> String {
        guard let since else { return "Offline" }
        let at = Calendar.current.isDateInToday(since)
            ? since.formatted(date: .omitted, time: .shortened)
            : since.formatted(date: .abbreviated, time: .shortened)
        return "Offline since \(at)"
    }

    private static func limit(_ which: String) -> String {
        switch which {
        case "daily": "Today's relay limit for your account is used up."
        case "phones": "Too many devices are connected to this computer."
        default: "The relay is busy."
        }
    }

    private static func limitDetail(_ which: String) -> String {
        switch which {
        case "daily": "It starts over at midnight UTC, and the app reconnects then."
        case "phones": "Close Arakun on one of them. The app tries again in a few minutes."
        default: "The app tries again in a few minutes."
        }
    }

    private func line(icon: String, _ text: String, detail: String?, tone: Color, retry: Bool = false) -> some View {
        HStack(alignment: .top, spacing: 10) {
            Icon(icon, size: 16).padding(.top, 2)
            VStack(alignment: .leading, spacing: 2) {
                Text(text).font(.callout)
                if let detail { Text(detail).font(.small).foregroundStyle(Color.textSubtle) }
                if retry {
                    Button("Try again") { model.reconnectNow() }
                        .buttonStyle(.outline)
                        .padding(.top, 8)
                }
            }
            Spacer(minLength: 0)
        }
        .foregroundStyle(tone)
        .padding(12)
        .card()
    }
}

extension SessionStatus {
    /// The word beside the status mark.
    var word: String {
        switch self {
        case .idle: "Done"
        case .working: "Working"
        case .needsInput: "Needs you"
        case .error: "Failed"
        }
    }
}

extension Date {
    /// "now", "4m", "3h", "2d": the inbox's short ages.
    var shortAgo: String {
        let s = max(0, Int(Date().timeIntervalSince(self)))
        switch s {
        case ..<60: return "now"
        case ..<3600: return "\(s / 60)m"
        case ..<86400: return "\(s / 3600)h"
        default: return "\(s / 86400)d"
        }
    }
}
