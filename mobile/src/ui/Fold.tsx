import { useEffect, useState, type ReactNode } from "react";
import { Animated, Easing, StyleSheet, View } from "react-native";

import { useTheme } from "../theme";
import { useReduceMotion } from "./motion";

export interface FoldProps {
  open: boolean;
  /** The `gap` of the column it is in, which goes with it: a folded one leaves no space behind. */
  gap?: number;
  children: ReactNode;
}

/**
 * What only shows while something else is chosen. It unfolds to its own height
 * and folds back, and what comes after it moves along. While it folds it shows
 * what it had, and neither a touch nor a screen reader reaches it.
 */
export function Fold({ open, gap = 0, children }: FoldProps) {
  const theme = useTheme();
  const still = useReduceMotion();
  const [grow] = useState(() => new Animated.Value(open ? 1 : 0));
  const [tall, setTall] = useState(0);
  // Neither open nor folded: on its way.
  const [moving, setMoving] = useState(false);
  const [was, setWas] = useState(open);
  const [last, setLast] = useState(children);
  if (was !== open) {
    setWas(open);
    setMoving(!still);
  }
  if (open && last !== children) setLast(children);

  useEffect(() => {
    const to = open ? 1 : 0;
    if (still) {
      grow.setValue(to);
      return;
    }
    const run = Animated.timing(grow, { toValue: to, duration: theme.motion.base, easing: Easing.out(Easing.cubic), useNativeDriver: false });
    run.start(({ finished }) => finished && setMoving(false));
    return () => run.stop();
  }, [open, still, grow, theme.motion.base]);

  const moves = moving && !still;
  if (!open && !moves) return null;
  return (
    <Animated.View
      pointerEvents={open ? "auto" : "none"}
      accessibilityElementsHidden={!open}
      importantForAccessibility={open ? "auto" : "no-hide-descendants"}
      aria-hidden={!open}
      // Its own height again once it is open, so what is in it can grow.
      style={moves ? [styles.clip, { height: Animated.multiply(grow, tall), marginTop: grow.interpolate({ inputRange: [0, 1], outputRange: [-gap, 0] }), opacity: grow }] : null}
    >
      <View onLayout={(e) => setTall(e.nativeEvent.layout.height)} style={{ gap }}>
        {open ? children : last}
      </View>
    </Animated.View>
  );
}

const styles = StyleSheet.create({
  clip: { overflow: "hidden" },
});
