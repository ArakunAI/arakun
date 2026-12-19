// Touch feedback: the short taps a hand feels when something it did went
// through, or did not. One place, so every screen means the same by each. The
// phone's own setting turns them off, and one without the motor ignores them.
import * as Haptics from "expo-haptics";

/**
 * What can be felt:
 * - `success`: a hold to allow completed.
 * - `error`: what was asked did not go out; said in words too, in a toast.
 * - `light`: a plain act went through: a message sent, a request denied, a turn stopped.
 * - `soft`: a dragged sheet passed the point where letting go closes it.
 */
export type Touch = "success" | "error" | "light" | "soft";

export function feel(what: Touch): void {
  let done: Promise<void>;
  if (what === "success") done = Haptics.notificationAsync(Haptics.NotificationFeedbackType.Success);
  else if (what === "error") done = Haptics.notificationAsync(Haptics.NotificationFeedbackType.Error);
  else done = Haptics.impactAsync(what === "soft" ? Haptics.ImpactFeedbackStyle.Soft : Haptics.ImpactFeedbackStyle.Light);
  // A phone that cannot is no error: the words on screen say what happened.
  done.catch(() => {});
}
