// The native side of the bridge to a paired watch (src/watch): it moves JSON
// and nothing more. iOS (WatchConnectivity) hands each command to JavaScript
// as a `command` event; Android (the Wearable Data Layer) starts the headless
// task `ArakunWatch` with it. Either way the answer goes back with `reply`.
import { requireOptionalNativeModule, type EventSubscription } from "expo-modules-core";

/** What the snapshot and the open session are posted as. */
export type WatchPostKind = "snapshot" | "session";

interface ArakunWatchModule {
  /** Answers command `id` with `json`, a `WatchReply`. */
  reply(id: string, json: string): void;
  /** Hands the watch `json`, the latest of its kind; dropped when no watch has the app. */
  post(kind: WatchPostKind, json: string): void;
  /** iOS only: wakes the watch app with the snapshot `json`, so its widgets follow with the app closed. */
  complication?(json: string): void;
  addListener(event: "command", fn: (e: { id: string; json: string }) => void): EventSubscription;
}

/** The headless task Android runs a command in. */
export const WATCH_TASK = "ArakunWatch";

/** Null in Expo Go, on the web, and anywhere the module was not built in. */
export const ArakunWatch = requireOptionalNativeModule<ArakunWatchModule>("ArakunWatch");
