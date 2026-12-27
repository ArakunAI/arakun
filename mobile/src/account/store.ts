import * as SecureStore from "expo-secure-store";

import type { Home, Local } from "../lib/keychain/keychain";
import type { SessionStore } from "./session";

// After the first unlock, so a notice can be answered while the phone is
// locked, and on this device only, so no backup carries it to another one.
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

/** Only while the phone is unlocked: nothing opens the keychain with the app closed. */
const KEYCHAIN_OPTIONS: SecureStore.SecureStoreOptions = {
  keychainService: "com.arakun.app.keychain",
  keychainAccessible: SecureStore.WHEN_UNLOCKED_THIS_DEVICE_ONLY,
};

/**
 * This phone's keys to the keychain of `account` (src/lib/keychain). It throws
 * when the store does not answer: taken for empty, the phone would make new
 * keys over the ones that were approved.
 */
export function keychainHome(account: number): Home {
  const key = `keychain.${account}`;
  return {
    async load() {
      const text = await SecureStore.getItemAsync(key, KEYCHAIN_OPTIONS);
      return text === null ? null : (JSON.parse(text) as Local);
    },
    async keep(local) {
      if (local) await SecureStore.setItemAsync(key, JSON.stringify(local), KEYCHAIN_OPTIONS);
      else await SecureStore.deleteItemAsync(key, KEYCHAIN_OPTIONS);
    },
  };
}

/** The session in the Keychain or the Keystore. Never in AsyncStorage or a log. */
export const secureSessionStore = secureItem("session");

/** The computer picked last, kept beside the session and forgotten with it. */
export const pickedComputerStore = secureItem("computer");

/** How each computer's session list is narrowed (src/lib/listPrefs.ts). No secret, but this is the one place the app keeps things. */
export const listPrefsStore = secureItem("list");

/** Android's push keys (src/push/keys.android.ts). iOS keeps its own where the notification extension reads them. */
export const pushKeysStore = secureItem("push");

/** "1" while the person wants notices on this phone (src/push/register.ts). */
export const noticeWantStore = secureItem("notify");

/** "0" once the person turned the Live Activity off (src/live). */
export const liveWantStore = secureItem("live");

/** "1" or "0" once the person answered whether to send crash reports (src/telemetry). */
export const crashConsentStore = secureItem("crashReports");
