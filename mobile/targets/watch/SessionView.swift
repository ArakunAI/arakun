import SwiftUI

/// One session: its last entries, what it asks, and a reply by dictation.
struct SessionView: View {
    let row: WatchRow
    @EnvironmentObject private var phone: Phone

    @State private var words = ""
    @State private var problem: String?
    @State private var busy = false
    @State private var confirmStop = false
    /// The command that failed, which Try again sends again.
    @State private var failed: WatchCommand?

    var body: some View {
        ScrollViewReader { scroll in
            List {
                if let session = phone.session {
                    ForEach(session.entries) { EntryRow(entry: $0) }
                    if let ask = session.ask { AskRows(ask: ask, session: session.id, run: run) }
                    replyField(session)
                    if session.status == .working { stopButton(session) }
                    Color.clear.frame(height: 1).id("end").listRowBackground(Color.clear)
                } else {
                    ProgressView().frame(maxWidth: .infinity)
                }
                if let problem {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(problem).foregroundStyle(Palette.error)
                        if let failed { Button(Strings.tryAgain) { Task { await run(failed) } } }
                    }
                }
            }
            .onChange(of: phone.session?.entries.last?.n) {
                withAnimation { scroll.scrollTo("end", anchor: .bottom) }
            }
        }
        .navigationTitle(row.title.isEmpty ? Strings.untitled : row.title)
        .task {
            phone.open(row.id)
            await run(.open(row.id))
        }
        .onDisappear {
            phone.close()
            Task { _ = await phone.send(.close(row.id)) }
        }
    }

    private func replyField(_ session: WatchSession) -> some View {
        // A TextField opens the system's input: dictation, Scribble or the keyboard.
        TextField(Strings.reply, text: $words)
            .submitLabel(.send)
            .onSubmit {
                let text = words.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !text.isEmpty else { return }
                // A free-text question takes the words as its answer; otherwise they are a prompt.
                if let ask = session.ask, ask.kind == .reply, let call = ask.call {
                    Task { await run(.answerWords(session.id, call: call, text: text), clearing: true) }
                } else {
                    Task { await run(.send(session.id, text: text), clearing: true) }
                }
            }
    }

    private func stopButton(_ session: WatchSession) -> some View {
        // Two taps, as Stop on the phone asks for.
        Button(confirmStop ? Strings.stopConfirm : Strings.stop, role: .destructive) {
            if confirmStop {
                confirmStop = false
                Task { await run(.stop(session.id)) }
            } else {
                confirmStop = true
            }
        }
    }

    private func run(_ command: WatchCommand) async {
        await run(command, clearing: false)
    }

    private func run(_ command: WatchCommand, clearing: Bool) async {
        // One command at a time: a second tap while the phone answers is dropped.
        guard !busy else { return }
        busy = true
        let reply = await phone.send(command)
        busy = false
        if reply.ok {
            problem = nil
            failed = nil
            if clearing { words = "" }
        } else {
            problem = Strings.why(reply.why)
            // A gone session or an answered question has nothing to try again.
            failed = reply.why == .offline ? command : nil
        }
    }
}

private struct EntryRow: View {
    let entry: WatchEntry

    var body: some View {
        switch entry.kind {
        case .user:
            Text(entry.text)
                .foregroundStyle(Palette.onAccent)
                .listRowBackground(RoundedRectangle(cornerRadius: 12).fill(Palette.accent))
        case .agent:
            Text(entry.text)
        case .tool, .notice:
            Text(entry.text).font(.footnote).foregroundStyle(Palette.textFaint).lineLimit(2)
        case .thought:
            Text(Strings.thinking).font(.footnote).foregroundStyle(Palette.textFaint)
        }
    }
}

/// What the session waits on, with its buttons.
private struct AskRows: View {
    let ask: WatchAsk
    let session: String
    let run: (WatchCommand) async -> Void

    var body: some View {
        Text(ask.text).font(.headline).foregroundStyle(Palette.attention)
        if ask.kind == .phone {
            Text(Strings.onPhone).font(.footnote).foregroundStyle(Palette.textSubtle)
        }
        if let call = ask.call, ask.kind == .permission || ask.kind == .question {
            ForEach(ask.options ?? []) { option in
                Button(option.label) { Task { await run(.answer(session, call: call, option: option.id)) } }
            }
        }
    }
}
