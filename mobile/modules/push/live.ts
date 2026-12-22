// The Live Activity on iOS (ios/ArakunLiveModule.swift). An update is JSON as
// core/src/phone/live.rs writes it; the native side seals it before iOS gets it.
import { requireOptionalNativeModule } from "expo-modules-core";

export interface ArakunLiveModule {
  /** Whether the system's settings let Arakun show Live Activities. */
  allowed(): boolean;
  /** The public half of the activity's keys; null when they could not be kept. */
  keys(): { p256dh: string; auth: string } | null;
  /** The running activity: its computer's name, and its push token once Apple gave one. */
  current(): { computer: string; token?: string } | null;
  /** Starts one that shows `first`, in place of any other. Only with the app on screen. */
  start(computer: string, first: string): Promise<void>;
  /** Ends it and forgets its keys. */
  forget(): Promise<void>;
  /** `onToken`: Apple gave it a push token, or a new one. `onSwiped`: the person took it away while it ran. */
  addListener(event: "onToken" | "onSwiped", fn: () => void): { remove(): void };
  /** For the gallery: shows `first`, and `then` after `seconds`, with the phone locked too. */
  tryOut(computer: string, first: string, then: string, seconds: number): Promise<void>;
  end(): Promise<void>;
}

/** Null on Android, on the web, in Expo Go and anywhere the module was not built in. */
export const ArakunLive = requireOptionalNativeModule<ArakunLiveModule>("ArakunLive");
