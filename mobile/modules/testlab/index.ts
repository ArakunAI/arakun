// Whether the app runs on one of Google's test devices. Google Play opens
// every uploaded build there for its pre-launch report, and a robot fills in
// each field and presses each button.
import { requireOptionalNativeModule } from "expo-modules-core";

interface ArakunTestLabModule {
  onTestDevice(): boolean;
}

/** Null on iOS, on the web and in Expo Go. */
const ArakunTestLab = requireOptionalNativeModule<ArakunTestLabModule>("ArakunTestLab");

export function onTestDevice(): boolean {
  return ArakunTestLab?.onTestDevice() ?? false;
}
