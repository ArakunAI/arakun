// Android opens a notice in JavaScript (background.android.ts), so the keys
// live in the Keystore through expo-secure-store, as the session does.
import { pushKeysStore } from "../account/store";
import type { PublicKeys } from "./keys";
import { b64url, makeKeys, publicKey, readKeys, storeKeys, type PushKeys } from "./webpush";

export type { PublicKeys } from "./keys";

/** Only keys already made: a notice can only be sealed to those. */
export async function keptKeys(): Promise<PushKeys | null> {
  const stored = await pushKeysStore.load();
  return stored ? readKeys(stored) : null;
}

export async function subscriptionKeys(): Promise<PublicKeys | null> {
  let keys = await keptKeys();
  if (!keys) {
    keys = makeKeys();
    if (!(await pushKeysStore.save(storeKeys(keys)))) return null;
  }
  return { p256dh: b64url(publicKey(keys)), auth: b64url(keys.auth) };
}

export async function forgetKeys(): Promise<void> {
  await pushKeysStore.save(null);
}
