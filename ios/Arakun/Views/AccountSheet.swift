import ArakunKit
import SwiftUI

/// What the account button opens: the signed-in account, its computers to
/// switch between, Plan limits, Settings and Reconnect.
struct AccountSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var limits = false
    @State private var settings = false

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 28) {
                    if let me = model.me {
                        section("Account") {
                            let via = Login.isEmail(me.login) ? "Email" : "GitHub"
                            row(icon: "globe", me.login, detail: me.plan.isEmpty ? via : "\(via) · \(me.plan) plan")
                        }
                    }
                    section("Computers") { computers }
                    section(nil) {
                        if model.machine != nil {
                            Button { limits = true } label: { row(icon: "check-list", "Plan limits", detail: nil, more: true) }
                                .buttonStyle(.plain)
                            divider
                        }
                        Button { settings = true } label: { row(icon: "wrench01", "Settings", detail: nil, more: true) }
                            .buttonStyle(.plain)
                        if model.machine != nil {
                            divider
                            Button { model.reconnectNow() } label: {
                                row(icon: "refresh01", "Reconnect", detail: model.isLinked ? "Connected" : nil)
                            }
                            .buttonStyle(.plain)
                            .disabled(model.isLinked)
                            .opacity(model.isLinked ? 0.5 : 1)
                        }
                    }
                }
                .padding(16)
                .frame(maxWidth: 640)
                .frame(maxWidth: .infinity)
            }
            .background(Color.ground.ignoresSafeArea())
            .navigationTitle("Account")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Done") { dismiss() }
                }
            }
            .sheet(isPresented: $limits) { PlanLimitsView() }
            .sheet(isPresented: $settings) { AccountView() }
            #if DEBUG
            .onAppear { if AppModel.isDemo, UserDefaults.standard.bool(forKey: "demoLimits") { limits = true } }
            #endif
        }
        .presentationBackground(Color.ground)
    }

    /// Every computer of the account; a tap on another one switches to it.
    @ViewBuilder private var computers: some View {
        if !model.machinesLoaded {
            LoadingRow(text: "Reading your computers").padding(.horizontal, 16)
        } else if model.machines.isEmpty {
            row(icon: "computer", "No computers yet", detail: "Turn on the Phone tab in Arakun on your computer.")
        }
        ForEach(Array(model.machines.enumerated()), id: \.element.id) { i, m in
            if i > 0 { divider }
            let current = m.id == model.machine?.id
            Button {
                dismiss()
                if !current { model.pick(m) }
            } label: {
                HStack(spacing: 0) {
                    MachineRow(machine: m)
                    if current {
                        Icon("tick02", size: 18).foregroundStyle(Color.amberInk).padding(.trailing, 16)
                    }
                }
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(current ? .isSelected : [])
        }
    }

    private var divider: some View {
        Rectangle().fill(Color.line).frame(height: 1).padding(.leading, 16)
    }

    private func section<Content: View>(_ title: String?, @ViewBuilder _ content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            if let title { Eyebrow(title).padding(.horizontal, 4) }
            VStack(alignment: .leading, spacing: 0) { content() }
                .frame(maxWidth: .infinity, alignment: .leading)
                .card()
        }
    }

    private func row(icon: String, _ title: String, detail: String?, more: Bool = false) -> some View {
        HStack(spacing: 12) {
            Icon(icon, size: 18).foregroundStyle(Color.textMuted)
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.geist(16, .medium))
                if let detail { Text(detail).font(.small).foregroundStyle(Color.textMuted) }
            }
            Spacer(minLength: 0)
            if more { Icon("arrow-right01", size: 14).foregroundStyle(Color.textFaint) }
        }
        .padding(16)
        .frame(minHeight: Tokens.Size.touch)
        .contentShape(Rectangle())
    }
}
