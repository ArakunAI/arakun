import * as SecureStore from "expo-secure-store";

import type { SessionStore } from "./session";

// After the first unlock, so a notice can be answered while the phone is
// locked, and on this device only, so no backup carries it to another one.
// What the iOS app's Keychain item does (ios/ArakunKit, KeychainSessionStore).
const OPTIONS: SecureStore.SecureStoreOptions = {
  keychainService: "com.arakun.app.account",
  keychainAccessible: SecureStore.AFTER_FIRST_UNLOCK_THIS_DEVICE_ONLY,
};
/** One item in the Keychain or the Keystore, kept as `OPTIONS` says. */
function secureItem(key: string): SessionStore {
  return {
    async load() {
      try {
        return await SecureStore.getItemAsync(key, OPTIONS);
      } catch {
        return null;
      }
    },
    async save(value) {
      try {
        if (value === null) await SecureStore.deleteItemAsync(key, OPTIONS);
        else await SecureStore.setItemAsync(key, value, OPTIONS);
        return true;
      } catch {
        return false;
      }
    },
  };
}

/** The session in the Keychain or the Keystore. Never in AsyncStorage or a log. */
export const secureSessionStore = secureItem("session");

/** The computer picked last, kept beside the session and forgotten with it. */
export const pickedComputerStore = secureItem("computer");
