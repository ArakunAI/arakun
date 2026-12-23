// The Live Activity on iOS (ios/ArakunLiveModule.swift). An update is JSON as
// core/src/phone/live.rs writes it; the native side seals it before iOS gets it.
import { requireOptionalNativeModule } from "expo-modules-core";

interface ArakunLiveModule {
  /** Whether the system's settings let Arakun show Live Activities. */
  allowed(): boolean;
  /** For the gallery: shows `first`, and `then` after `seconds`, with the phone locked too. */
  tryOut(computer: string, first: string, then: string, seconds: number): Promise<void>;
  end(): Promise<void>;
}

/** Null on Android, on the web, in Expo Go and anywhere the module was not built in. */
export const ArakunLive = requireOptionalNativeModule<ArakunLiveModule>("ArakunLive");
