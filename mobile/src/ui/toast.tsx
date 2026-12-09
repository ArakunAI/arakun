import { useEffect, useState } from "react";
import { AccessibilityInfo, Animated, StyleSheet } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { currentToast, subscribeToast } from "../lib/toast";
import { useTheme } from "../theme";
import { Glass, useLiquidGlass } from "./Glass";
import { useReduceMotion } from "./motion";
import { Text } from "./Text";

// A short line at the bottom of the screen that goes by itself, as on the
// phone page. Anything can call `toast`, the shared code in src/lib too, so
// the line is kept there; the root layout shows it.
export { lastToast, toast } from "../lib/toast";

const SHOW_MS = 2200;

/** Where toasts show; once, in the root layout. */
export function Toaster() {
  const theme = useTheme();
  const still = useReduceMotion();
  const insets = useSafeAreaInsets();
  const [said, setSaid] = useState("");
  const [shown, setShown] = useState(false);
  const [fade] = useState(() => new Animated.Value(0));
  const glass = useLiquidGlass();
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const off = subscribeToast(() => {
      const { text } = currentToast();
      // A screen reader hears it even where no live region reaches.
      AccessibilityInfo.announceForAccessibility(text);
      setSaid(text);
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
          backgroundColor: glass ? "transparent" : theme.color.raised,
          borderColor: glass ? "transparent" : theme.color.border,
          borderRadius: theme.radius.xl,
          paddingVertical: theme.space.md,
          paddingHorizontal: theme.space.lg,
        },
      ]}
    >
      {glass ? <Glass fill={theme.color.raised} style={[StyleSheet.absoluteFill, { borderRadius: theme.radius.xl }, styles.clip]} /> : null}
      <Text variant="callout">{said}</Text>
    </Animated.View>
  );
}

const styles = StyleSheet.create({
  toast: { position: "absolute", alignSelf: "center", borderWidth: StyleSheet.hairlineWidth },
  clip: { overflow: "hidden" },
});
