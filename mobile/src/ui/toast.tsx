import { useEffect, useState } from "react";
import { AccessibilityInfo, Animated, StyleSheet } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { useTheme } from "../theme";
import { useReduceMotion } from "./motion";
import { Text } from "./Text";

// A short line at the bottom of the screen that goes by itself, as on the
// phone page. Anything can call `toast`; the root layout shows it.

const SHOW_MS = 2200;

let current = { text: "", at: 0 };
const listeners = new Set<() => void>();

export function toast(text: string): void {
  current = { text, at: Date.now() };
  for (const fn of listeners) fn();
  // A screen reader hears it even where no live region reaches.
  AccessibilityInfo.announceForAccessibility(text);
}

/** The last line said, for tests. */
export function lastToast(): string {
  return current.text;
}

function subscribe(fn: () => void) {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

/** Where toasts show; once, in the root layout. */
export function Toaster() {
  const theme = useTheme();
  const still = useReduceMotion();
  const insets = useSafeAreaInsets();
  const [said, setSaid] = useState("");
  const [shown, setShown] = useState(false);
  const [fade] = useState(() => new Animated.Value(0));
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const off = subscribe(() => {
      setSaid(current.text);
      setShown(true);
      clearTimeout(timer);
      timer = setTimeout(() => setShown(false), SHOW_MS);
    });
    return () => {
      off();
      clearTimeout(timer);
    };
  }, []);
  useEffect(() => {
    const to = shown ? 1 : 0;
    if (still) fade.setValue(to);
    else Animated.timing(fade, { toValue: to, duration: theme.motion.fast, useNativeDriver: false }).start();
  }, [shown, still, fade, theme.motion.fast]);
  if (!said) return null;
  return (
    <Animated.View
      pointerEvents="none"
      accessibilityLiveRegion="polite"
      style={[
        styles.toast,
        {
          opacity: fade,
          bottom: insets.bottom + theme.space.xxxl * 3,
          backgroundColor: theme.color.raised,
          borderColor: theme.color.border,
          borderRadius: theme.radius.xl,
          paddingVertical: theme.space.md,
          paddingHorizontal: theme.space.lg,
        },
      ]}
    >
      <Text variant="callout">{said}</Text>
    </Animated.View>
  );
}

const styles = StyleSheet.create({
  toast: { position: "absolute", alignSelf: "center", borderWidth: StyleSheet.hairlineWidth },
});
