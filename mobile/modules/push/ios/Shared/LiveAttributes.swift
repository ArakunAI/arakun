// The Live Activity's type. The app starts it and the widget target draws it,
// and ActivityKit matches the two by the type's name, so both compile this file.
#if os(iOS)
import ActivityKit

public struct ArakunLiveAttributes: ActivityAttributes {
    /// What Apple is handed: one sealed update (LiveUpdate.swift).
    public struct ContentState: Codable, Hashable {
        public var e: String

        public init(e: String) { self.e = e }
    }

    /// The computer's name. The app gives it when it starts the activity; no push carries it.
    public var computer: String

    public init(computer: String) { self.computer = computer }
}
#endif
