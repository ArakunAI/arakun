// The push module on iOS (ios/ArakunPushModule.swift). Android and the page
// have none: they keep their keys in JavaScript (src/push/keys.*.ts).
import { requireOptionalNativeModule } from "expo-modules-core";

interface ArakunPushModule {
  keys(): { p256dh: string; auth: string } | null;
  forget(): void;
}

/** Null in Expo Go and anywhere the module was not built in. */
export const ArakunPush = requireOptionalNativeModule<ArakunPushModule>("ArakunPush");
