// iOS opens a notice in its notification service extension, which runs no
// JavaScript, so the keys are made and kept by the native module
// (modules/push), in the Keychain group the app shares with the extension.
import { ArakunPush } from "../../modules/push";
import type { PublicKeys } from "./keys";

export type { PublicKeys } from "./keys";

export async function subscriptionKeys(): Promise<PublicKeys | null> {
  return ArakunPush?.keys() ?? null;
}

export async function forgetKeys(): Promise<void> {
  ArakunPush?.forget();
}
