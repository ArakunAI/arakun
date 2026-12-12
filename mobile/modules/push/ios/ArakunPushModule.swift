import ExpoModulesCore

/// The push keys for JavaScript: made and kept here, in the Keychain group the
/// app shares with its notification service extension, so the extension can
/// open a notice with the app closed. JavaScript gets only the public half.
public class ArakunPushModule: Module {
    /// `<team>.com.arakun.ios.shared`: the config plugin names it in Info.plist,
    /// so the build fills in the team, and the extension reads the same key.
    private var store: PushKeyStore {
        PushKeyStore(accessGroup: Bundle.main.object(forInfoDictionaryKey: "ArakunKeychainGroup") as? String)
    }

    public func definition() -> ModuleDefinition {
        Name("ArakunPush")

        /// The keys kept, or new ones kept now, as the subscription carries
        /// them; nil when the Keychain would not keep them.
        Function("keys") { () -> [String: String]? in
            guard let keys = self.store.loadOrMake() else { return nil }
            return ["p256dh": Base64URL.encode(keys.publicKey), "auth": Base64URL.encode(keys.auth)]
        }

        /// Signed out: notices sealed to these keys can no longer be read.
        Function("forget") {
            self.store.forget()
        }
    }
}
