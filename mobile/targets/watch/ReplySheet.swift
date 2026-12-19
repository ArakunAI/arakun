import SwiftUI

/// What to say to a session: dictated, or one of the answers that come up most.
struct ReplySheet: View {
    /// The question the words answer, when the session asked one that takes words.
    let asks: String?
    let send: (String) -> Void

    var body: some View {
        ScrollView {
            VStack(spacing: 6) {
                if let asks { Text(asks).font(.footnote).foregroundStyle(Palette.textSubtle).frame(maxWidth: .infinity, alignment: .leading) }
                // The system's input: dictation, Scribble or the keyboard.
                TextFieldLink(prompt: Text(asks ?? Strings.reply)) {
                    Label(Strings.dictate, systemImage: "mic.fill")
                } onSubmit: { send($0) }
                    .buttonStyle(.borderedProminent)
                    .foregroundStyle(Palette.onAccent)
                ForEach(Strings.quickReplies, id: \.self) { words in
                    Button(words) { send(words) }
                }
            }
            .padding(.horizontal, 4)
        }
        .navigationTitle(Strings.reply)
    }
}
