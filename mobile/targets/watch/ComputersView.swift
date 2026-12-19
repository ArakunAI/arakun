import SwiftUI

/// The account's computers. Picking one changes the phone's pick too: the
/// phone and its watch always show the same computer.
struct ComputersView: View {
    @EnvironmentObject private var phone: Phone
    @Environment(\.dismiss) private var dismiss
    @State private var busy: String?
    @State private var problem: String?

    var body: some View {
        NavigationStack {
            List {
                if let problem { Text(problem).font(.footnote).foregroundStyle(Palette.error).listRowBackground(Color.clear) }
                if let computers = phone.snapshot?.computers {
                    ForEach(computers) { computer in
                        Button { pick(computer) } label: { row(computer) }
                            .disabled(busy != nil)
                    }
                } else if problem == nil {
                    ProgressView().frame(maxWidth: .infinity).listRowBackground(Color.clear)
                }
            }
            .navigationTitle(Strings.computers)
        }
        .task {
            let reply = await phone.send(.computers)
            if !reply.ok { problem = Strings.why(reply.why) }
        }
    }

    private func row(_ computer: WatchComputer) -> some View {
        let picked = computer.label == phone.snapshot?.label
        return HStack(spacing: 8) {
            Circle()
                .strokeBorder(computer.online ? Palette.success : Palette.textFaint, lineWidth: 1.5)
                .background(Circle().fill(computer.online ? Palette.success : .clear))
                .frame(width: 8, height: 8)
                .accessibilityHidden(true)
            Text(computer.name).foregroundStyle(computer.online ? Palette.text : Palette.textSubtle)
            Spacer()
            if busy == computer.label { ProgressView() } else if picked { Image(systemName: "checkmark").foregroundStyle(Palette.accent).accessibilityHidden(true) }
        }
        .accessibilityElement(children: .combine)
        .accessibilityValue([computer.online ? Strings.online : Strings.offline, picked ? Strings.picked : nil].compactMap { $0 }.joined(separator: ", "))
    }

    private func pick(_ computer: WatchComputer) {
        guard computer.label != phone.snapshot?.label else { return dismiss() }
        busy = computer.label
        Task {
            let reply = await phone.send(.pick(computer.label))
            busy = nil
            if reply.ok { dismiss() } else { problem = Strings.why(reply.why) }
        }
    }
}
