// The list the phone's own widgets draw (targets/widget on iOS, the home
// screen widget on Android): the native side keeps one JSON string where the
// widget reads it and asks the system to redraw. src/widgets writes it.
import { requireOptionalNativeModule } from "expo-modules-core";

interface ArakunWidgetsModule {
  /** Keeps `json`, a `WatchSnapshot` (src/watch/format.ts), and redraws the widgets. */
  set(json: string): void;
  /** What was kept last; null before the first. */
  get(): string | null;
}

/** Null in Expo Go, on the web, and anywhere the module was not built in. */
export const ArakunWidgets = requireOptionalNativeModule<ArakunWidgetsModule>("ArakunWidgets");
