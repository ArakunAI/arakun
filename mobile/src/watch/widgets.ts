// What the watch's widgets show, handed over only when it changed: on iOS
// the complication transfer that wakes the Apple Watch app, on Android the
// snapshot the Wear OS Tile reads. The bridge (start.ts), the phone's own
// widget feed (src/widgets/start.ts) and a notice opened with the app closed
// (src/push/task.android.ts) all come through here.
import { Platform } from "react-native";

import { ArakunWatch } from "../../modules/watch";
import { type WatchSnapshot, widgetKey } from "./format";

/** What the watch's widgets last showed (`widgetKey`). */
let shown = "";

/** Hands the watch `list` when what its widgets show changed. */
export function wakeWatchWidgets(list: WatchSnapshot): void {
  const key = widgetKey(list);
  if (key === shown) return;
  shown = key;
  const native = ArakunWatch;
  if (!native) return;
  const json = JSON.stringify(list);
  // The watch keeps its own places and computers when this list has none (wear/ Model.kt `keepingExtras`).
  if (Platform.OS === "android") native.post("snapshot", json);
  else native.complication?.(json);
}

/** The bridge posted `list` as the snapshot already: on Android the Tile has it, so it is not posted again. */
export function postedSnapshot(list: WatchSnapshot): void {
  if (Platform.OS === "android") shown = widgetKey(list);
  else wakeWatchWidgets(list);
}
