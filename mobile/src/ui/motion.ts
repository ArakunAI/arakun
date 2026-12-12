import { useEffect, useState } from "react";
import { AccessibilityInfo } from "react-native";

// The system's last answer. The question is asynchronous on every platform,
// so a part drawn after the first answer starts still at once instead of
// moving for a frame.
let known = false;

/**
 * Whether the system asks for less motion: Reduce Motion on iOS, Remove
 * animations on Android, prefers-reduced-motion in the browser. Everything in
 * the kit that moves on its own holds still while this is true.
 */
export function useReduceMotion(): boolean {
  const [reduce, setReduce] = useState(known);
  useEffect(() => {
    let live = true;
    const set = (on: boolean) => {
      known = on;
      if (live) setReduce(on);
    };
    AccessibilityInfo.isReduceMotionEnabled().then(set, () => {});
    const sub = AccessibilityInfo.addEventListener("reduceMotionChanged", set);
    return () => {
      live = false;
      sub.remove();
    };
  }, []);
  return reduce;
}
