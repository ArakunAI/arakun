import { useCallback, useEffect, useRef, useState } from "react";
import { Animated, Easing, Pressable, StyleSheet, type GestureResponderEvent } from "react-native";

import { useTheme } from "../theme";
import { feel } from "./haptics";
import type { PressState } from "./pointer";
import { Text } from "./Text";
import { toast } from "./toast";

// How long the first of two presses waits for the second.
const ARMED_MS = 3000;

export interface HoldButtonProps {
  /** Called once the hold is over, or on the second of two presses. */
  onDone: () => void;
  /** What it does, lower case: "allow". The button says "Hold to allow". */
  verb?: string;
  /** How long to hold, in ms; motion.hold (700) when left out. */
  holdMs?: number;
  disabled?: boolean;
  /** What it allows, for a screen reader, where several holds are on one screen: the session's title. */
  subject?: string;
}

/** Whether a press came from a key (Enter or Space on the web), not a finger or a mouse. */
function byKey(e: GestureResponderEvent): boolean {
  const n = e?.nativeEvent as unknown as { key?: unknown } | undefined;
  return typeof n?.key === "string";
}

/**
 * "Hold to allow", as docs/design.md "Permission card" has it: a finger holds
 * it for `holdMs` while amber fills it, so a stray tap allows nothing. A quick
 * tap says to hold instead. A screen reader or a keyboard cannot hold, so for
 * them two presses do it: the first one arms, and the button then says "Press
 * again to allow".
 */
export function HoldButton({ onDone, verb = "allow", holdMs, disabled, subject }: HoldButtonProps) {
  const theme = useTheme();
  const ms = holdMs ?? theme.motion.hold;
  // Half way through the fill: the words turn to the ink that reads on amber.
  const [late, setLate] = useState(false);
  const [armed, setArmed] = useState(false);
  const [fill] = useState(() => new Animated.Value(0));
  const holdTimer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const lateTimer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const armTimer = useRef<ReturnType<typeof setTimeout>>(undefined);
  // The hold answered: the press that ends it must not count as a tap.
  const done = useRef(false);
  const latest = useRef(onDone);
  useEffect(() => {
    latest.current = onDone;
  });

  useEffect(
    () => () => {
      clearTimeout(holdTimer.current);
      clearTimeout(lateTimer.current);
      clearTimeout(armTimer.current);
    },
    [],
  );

  const stopFill = useCallback(() => {
    fill.stopAnimation();
    fill.setValue(0);
  }, [fill]);

  const start = () => {
    done.current = false;
    clearTimeout(holdTimer.current);
    clearTimeout(lateTimer.current);
    lateTimer.current = setTimeout(() => setLate(true), ms / 2);
    // The fill shows how long is left; it is progress, not decoration, so it
    // runs with Reduce Motion too.
    Animated.timing(fill, { toValue: 1, duration: ms, easing: Easing.linear, useNativeDriver: false }).start();
    holdTimer.current = setTimeout(() => {
      done.current = true;
      setLate(false);
      stopFill();
      feel("success");
      latest.current();
    }, ms);
  };

  const stop = () => {
    clearTimeout(holdTimer.current);
    clearTimeout(lateTimer.current);
    setLate(false);
    stopFill();
  };

  // The first press arms; a second within ARMED_MS answers.
  const second = () => {
    clearTimeout(armTimer.current);
    if (armed) {
      setArmed(false);
      latest.current();
      return;
    }
    setArmed(true);
    armTimer.current = setTimeout(() => setArmed(false), ARMED_MS);
  };

  const word = armed ? `Press again to ${verb}` : `Hold to ${verb}`;
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={[armed ? word : `Hold to ${verb}, or press twice`, subject].filter(Boolean).join(", ")}
      accessibilityState={{ disabled: !!disabled }}
      // A screen reader's double tap comes here, with no finger to hold.
      accessibilityActions={[{ name: "activate" }]}
      onAccessibilityAction={(e) => e.nativeEvent.actionName === "activate" && second()}
      disabled={disabled}
      onPressIn={start}
      onPressOut={stop}
      onPress={(e) => {
        if (done.current) {
          done.current = false;
          return;
        }
        if (byKey(e)) second();
        else toast(`Hold to ${verb}`);
      }}
      style={({ hovered }: PressState) => [
        styles.hold,
        {
          minHeight: theme.size.touch + theme.space.xs,
          paddingHorizontal: theme.space.xl,
          borderRadius: theme.radius.md,
          backgroundColor: hovered ? theme.color.fillSelected : theme.color.raised,
          borderColor: theme.color.accentInk,
          borderWidth: theme.space.xxs * 0.75,
        },
        disabled && styles.disabled,
      ]}
    >
      <Animated.View
        style={[
          StyleSheet.absoluteFill,
          { backgroundColor: theme.color.accent, width: fill.interpolate({ inputRange: [0, 1], outputRange: ["0%", "100%"] }) },
        ]}
      />
      <Text variant="button" tone={late ? "onAccent" : armed ? "attention" : "text"}>
        {word}
      </Text>
    </Pressable>
  );
}

const styles = StyleSheet.create({
  hold: { flexGrow: 1, alignItems: "center", justifyContent: "center", overflow: "hidden" },
  disabled: { opacity: 0.4 },
});
