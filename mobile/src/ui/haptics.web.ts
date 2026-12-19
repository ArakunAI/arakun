// The page gives no touch feedback: a browser's only motor is a buzz
// (navigator.vibrate), which is not what these mean, and iOS has none at all.
// Its own file, so the page's bundle leaves expo-haptics out.

export type Touch = "success" | "error" | "light" | "soft";

export function feel(what: Touch): void {
  void what;
}
