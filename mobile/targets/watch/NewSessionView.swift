import SwiftUI

/// Starts a session: pick where, say the prompt.
struct NewSessionView: View {
    /// The new session's id and the words it started with, to open it.
    let started: (String, String) -> Void

    @EnvironmentObject private var phone: Phone
    @Environment(\.dismiss) private var dismiss
    @State private var busy = false
    @State private var problem: String?
    @State private var failures = 0

    var body: some View {
        NavigationStack {
            List {
                if busy {
                    HStack(spacing: 8) { ProgressView(); Text(Strings.starting) }.listRowBackground(Color.clear)
                } else {
                    if let problem { Text(problem).font(.footnote).foregroundStyle(Palette.error).listRowBackground(Color.clear) }
                    let places = phone.snapshot?.places ?? []
                    if places.isEmpty { Text(Strings.noPlaces).foregroundStyle(Palette.textSubtle).listRowBackground(Color.clear) }
                    Section(Strings.whereToStart) {
                        ForEach(places) { place in
                            // Picking a place opens the system's input for the prompt.
                            TextFieldLink(prompt: Text(Strings.prompt)) {
                                Text(title(place))
                            } onSubmit: { start(place, $0) }
                        }
                    }
                }
            }
            .navigationTitle(Strings.newSession)
        }
        .sensoryFeedback(.error, trigger: failures)
    }

    private func start(_ place: WatchPlace, _ words: String) {
        let text = words.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !busy else { return }
        busy = true
        Task {
            let reply = await phone.send(.start(env: place.path, text: text))
            busy = false
            if reply.ok, let id = reply.id {
                dismiss()
                started(id, text)
            } else {
                problem = Strings.why(reply.why)
                failures += 1
            }
        }
    }
}
