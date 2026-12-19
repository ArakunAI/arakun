import SwiftUI

/// One session: its last entries, what it asks, and a reply.
struct SessionView: View {
    let route: SessionRoute
    @EnvironmentObject private var phone: Phone
    @Environment(\.isLuminanceReduced) private var wristDown

    @State private var problem: String?
    @State private var busy = false
    @State private var replying = false
    @State private var confirmStop = false
    /// The command that failed, which Try again sends again.
    @State private var failed: WatchCommand?
    @State private var sent = 0
    @State private var failures = 0

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 6) {
                if let session = phone.session {
                    ForEach(session.entries) { EntryRow(entry: $0) }
                    if session.status == .working { WorkingLine() }
                    if session.queue > 0 { faint(Strings.queued(session.queue)) }
                    if let ask = session.ask {
                        // With the wrist down nothing can be pressed, so the buttons go.
                        AskCard(ask: ask, session: session.id, buttons: !wristDown, run: run)
                    }
                } else if problem == nil {
                    ProgressView().frame(maxWidth: .infinity)
                }
                if let problem {
                    Text(problem).foregroundStyle(Palette.error)
                    if let failed { Button(Strings.tryAgain) { Task { await run(failed) } } }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 4)
        }
        // The newest entry is at the bottom, and that is where the screen opens.
        .defaultScrollAnchor(.bottom)
        .navigationTitle(title)
        .toolbar {
            if let session = phone.session, !wristDown {
                ToolbarItemGroup(placement: .bottomBar) {
                    // watchOS fills a toolbar button with its tint; an icon left in the tint vanishes into it.
                    replyButton(session)
                    Spacer()
                    if session.status == .working {
                        Button(role: .destructive) { confirmStop = true } label: { Image(systemName: "stop.fill").foregroundStyle(Palette.text) }
                            .tint(Palette.error)
                            .accessibilityLabel(Strings.stop)
                    }
                }
            }
        }
        .sheet(isPresented: $replying) {
            ReplySheet(asks: phone.session?.ask?.kind == .reply ? phone.session?.ask?.text : nil) { words in
                replying = false
                if let session = phone.session, let command = reply(words, to: session) { Task { await run(command) } }
            }
        }
        .confirmationDialog(Strings.stopTitle, isPresented: $confirmStop) {
            Button(Strings.stop, role: .destructive) { Task { await run(.stop(route.id)) } }
            Button(Strings.cancel, role: .cancel) {}
        }
        .sensoryFeedback(.success, trigger: sent)
        .sensoryFeedback(.error, trigger: failures)
        .task {
            phone.open(route.id)
            await run(.open(route.id))
        }
        .onDisappear {
            phone.close()
            Task { _ = await phone.send(.close(route.id)) }
        }
    }

    private var title: String {
        let name = phone.session?.title ?? route.title
        return name.isEmpty ? Strings.untitled : name
    }

    /// Reply is what Double Tap presses, unless a permission's Allow is on screen.
    @ViewBuilder private func replyButton(_ session: WatchSession) -> some View {
        let button = Button { replying = true } label: { Label(Strings.reply, systemImage: "mic.fill").foregroundStyle(Palette.onAccent) }
        if session.ask.flatMap(mainOption) == nil { button.doubleTap() } else { button }
    }

    private func faint(_ text: String) -> some View {
        Text(text).font(.footnote).foregroundStyle(Palette.textFaint)
    }

    private func run(_ command: WatchCommand) async {
        // One command at a time: a second tap while the phone answers is dropped.
        guard !busy else { return }
        busy = true
        let reply = await phone.send(command)
        busy = false
        // Opening and closing are not something the person did: no tap for them.
        let silent = command == .open(route.id)
        if reply.ok {
            problem = nil
            failed = nil
            if !silent { sent += 1 }
        } else {
            problem = Strings.why(reply.why)
            failed = canRetry(reply.why) ? command : nil
            failures += 1
        }
    }
}

extension View {
    /// The button Double Tap presses, on the watches that have it.
    @ViewBuilder func doubleTap() -> some View {
        if #available(watchOS 11.0, *) { handGestureShortcut(.primaryAction) } else { self }
    }
}

private struct EntryRow: View {
    let entry: WatchEntry

    var body: some View {
        switch entry.kind {
        case .user:
            Text(entry.text)
                .padding(.horizontal, 9)
                .padding(.vertical, 6)
                .background(Palette.raised, in: RoundedRectangle(cornerRadius: 14))
                .frame(maxWidth: .infinity, alignment: .trailing)
                .padding(.leading, 20)
        case .agent:
            Text(entry.text)
        case .tool, .notice:
            Text(entry.text).font(.footnote).foregroundStyle(Palette.textFaint).lineLimit(2)
        case .thought:
            Text(Strings.thinking).font(.footnote).foregroundStyle(Palette.textFaint)
        }
    }
}

private struct WorkingLine: View {
    var body: some View {
        HStack(spacing: 6) {
            StatusMark(status: .working)
            Text(Strings.working).font(.footnote).foregroundStyle(Palette.link)
        }
        .accessibilityElement(children: .combine)
    }
}

/// What the session waits on, in a card, with its buttons under it.
private struct AskCard: View {
    let ask: WatchAsk
    let session: String
    let buttons: Bool
    let run: (WatchCommand) async -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(ask.text)
            if ask.kind == .phone {
                Text(Strings.onPhone).font(.footnote).foregroundStyle(Palette.textSubtle)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 9)
        .padding(.vertical, 7)
        .background(Palette.accent.opacity(0.1), in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(Palette.accent.opacity(0.45)))

        if buttons, let call = ask.call, ask.kind == .permission || ask.kind == .question {
            let main = mainOption(ask)
            if let main {
                Button(main.label) { answer(main, call) }
                    .buttonStyle(.borderedProminent)
                    .foregroundStyle(Palette.onAccent)
                    .doubleTap()
            }
            ForEach((ask.options ?? []).filter { $0 != main }) { option in
                if option.denies {
                    Button(option.label, role: .destructive) { answer(option, call) }
                } else {
                    Button(option.label) { answer(option, call) }
                }
            }
        }
    }

    private func answer(_ option: WatchOption, _ call: String) {
        Task { await run(.answer(session, call: call, option: option.id)) }
    }
}
