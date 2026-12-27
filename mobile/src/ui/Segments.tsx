import { useEffect, useState } from "react";
import { Animated, Easing, Pressable, StyleSheet, View } from "react-native";

import { useTheme } from "../theme";
import { useReduceMotion } from "./motion";
import type { PressState } from "./pointer";
import { Text } from "./Text";

export interface SegmentsProps<K extends string> {
  /** What they choose, for a screen reader: "Keep it". */
  label: string;
  options: readonly { key: K; label: string }[];
  value: K;
  onChange: (key: K) => void;
  disabled?: boolean;
}

/** Two or three choices side by side, one of them picked. The mark glides to the one pressed. */
export function Segments<K extends string>({ label, options, value, onChange, disabled }: SegmentsProps<K>) {
  const theme = useTheme();
  const still = useReduceMotion();
  const at = Math.max(0, options.findIndex((o) => o.key === value));
  const [place] = useState(() => new Animated.Value(at));
  useEffect(() => {
    if (still) return place.setValue(at);
    const run = Animated.timing(place, { toValue: at, duration: theme.motion.fast, easing: Easing.out(Easing.cubic), useNativeDriver: false });
    run.start();
    return () => run.stop();
  }, [at, still, place, theme.motion.fast]);
  const share = 100 / options.length;
  return (
    <View
      accessibilityRole="radiogroup"
      accessibilityLabel={label}
      style={[
        styles.box,
        { padding: theme.space.xxs, borderRadius: theme.radius.md, borderColor: theme.color.border, backgroundColor: theme.color.sunk },
        disabled && styles.faint,
      ]}
    >
      <View style={styles.line}>
        <Animated.View
          pointerEvents="none"
          style={[
            styles.mark,
            {
              width: `${share}%`,
              left: place.interpolate({ inputRange: [0, 1], outputRange: ["0%", `${share}%`] }),
              borderRadius: theme.radius.sm,
              backgroundColor: theme.color.fillSelected,
            },
          ]}
        />
        {options.map((o) => (
          <Pressable
            key={o.key}
            accessibilityRole="radio"
            accessibilityLabel={o.label}
            accessibilityState={{ checked: o.key === value, disabled: !!disabled }}
            disabled={disabled}
            onPress={() => onChange(o.key)}
            style={({ pressed, hovered }: PressState) => [
              styles.one,
              { minHeight: theme.size.bar, paddingHorizontal: theme.space.md, borderRadius: theme.radius.sm },
              (pressed || hovered) && { backgroundColor: theme.color.fillHover },
            ]}
          >
            <Text variant="buttonSmall" tone={o.key === value ? "text" : "textSubtle"} style={styles.word}>
              {o.label}
            </Text>
          </Pressable>
        ))}
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  box: { borderWidth: StyleSheet.hairlineWidth },
  line: { flexDirection: "row" },
  mark: { position: "absolute", top: 0, bottom: 0 },
  one: { flex: 1, minWidth: 0, alignItems: "center", justifyContent: "center" },
  word: { textAlign: "center" },
  faint: { opacity: 0.4 },
});
