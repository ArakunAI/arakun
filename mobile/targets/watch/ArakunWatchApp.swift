import SwiftUI

@main
struct ArakunWatchApp: App {
    @StateObject private var phone = Phone.shared

    var body: some Scene {
        WindowGroup {
            SessionsView()
                .environmentObject(phone)
                .tint(Palette.accent)
        }
    }
}
