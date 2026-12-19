import { useEffect, useState } from "react";
import { Animated, Easing, StyleSheet, View } from "react-native";

import { tokens, useTheme } from "../theme";
import { useReduceMotion } from "./motion";
import { Text } from "./Text";

/** A session's state, as docs/design.md "Status" names them. */
export type SessionState = "working" | "needsYou" | "done" | "failed";

const WORD: Record<SessionState, string> = {
  working: "Working",
  needsYou: "Needs you",
  done: "Done",
  failed: "Failed",
};

// The mark is drawn at the phone page's size.
const MARK = 8;

export interface StatusMarkProps {
  state: SessionState;
}

/**
 * The mark alone: a blue ring pulsing slowly while working (still with
 * Reduce Motion), an amber dot when it needs you, a red one when it failed,
 * nothing when done. Hidden from screen readers: the word goes next to it.
 */
export function StatusMark({ state }: StatusMarkProps) {
  const theme = useTheme();
  const still = useReduceMotion();
  const [pulse] = useState(() => new Animated.Value(1));
  const working = state === "working";

  useEffect(() => {
    pulse.setValue(1);
    // Only a working session moves, and nothing moves with Reduce Motion.
    if (!working || still) return;
    const half = theme.motion.pulse / 2;
    const ease = Easing.inOut(Easing.ease);
    const loop = Animated.loop(
      Animated.sequence([
        Animated.timing(pulse, { toValue: 0.35, duration: half, easing: ease, useNativeDriver: false }),
        Animated.timing(pulse, { toValue: 1, duration: half, easing: ease, useNativeDriver: false }),
      ]),
    );
    loop.start();
    return () => loop.stop();
  }, [working, still, pulse, theme.motion.pulse]);

  if (state === "done") return null;
  const color = theme.color[tokens.status[state]];
  return (
    <Animated.View
      testID={`mark-${state}`}
      // One prop for every platform: the web's DOM does not know the two native ones.
      aria-hidden
      style={[
        styles.mark,
        working ? { borderWidth: 1.5, borderColor: color, opacity: pulse } : { backgroundColor: color },
      ]}
    />
  );
}

export interface StatusProps {
  state: SessionState;
  /** What follows the word: how long, what it asks, when. */
  detail?: string;
}

/** The mark and the word, never the color alone: "Working · 2 min". */
export function Status({ state, detail }: StatusProps) {
  const theme = useTheme();
  const words = [WORD[state], detail].filter(Boolean).join(" · ");
  return (
    <View style={[styles.row, { gap: theme.space.sm }]} accessible accessibilityLabel={words}>
      <StatusMark state={state} />
      <Text variant="callout" tone={state === "failed" ? "error" : state === "needsYou" ? "text" : "textSubtle"}>
        {words}
      </Text>
    </View>
  );
}

const styles = StyleSheet.create({
  mark: { width: MARK, height: MARK, borderRadius: MARK / 2 },
  row: { flexDirection: "row", alignItems: "center" },
});
