import { Pressable, StyleSheet, View } from "react-native";

import { useTheme } from "../theme";
import { Icon } from "./Icon";
import type { PressState } from "./pointer";
import { Text } from "./Text";

export interface ChipProps {
  /** What it sets, for a screen reader: "Project". Not drawn. */
  name: string;
  /** What it is set to: "arakun". */
  label: string;
  /** More of the same, fainter: the agent's model. */
  detail?: string;
  /** Makes it a button, with a chevron: it opens its choices. Left out, it only says its value. */
  onPress?: () => void;
  /** Its choices show now. */
  open?: boolean;
  /** Given, the chip is one of a row of choices and this says whether it is the one picked: no chevron, and a press picks it. */
  selected?: boolean;
}

/**
 * A setting as a pill: what it is set to, and a tap for its choices. Several
 * sit in a row under what they belong to and wrap when their words are long.
 * With `selected` it is one choice of several, as over a list that it narrows.
 */
export function Chip({ name, label, detail, onPress, open, selected }: ChipProps) {
  const theme = useTheme();
  const side = theme.size.toolbar;
  const choice = selected !== undefined;
  // A choice is named by its own words: the row it is in says what they choose.
  const said = [choice ? "" : name, [label, detail].filter(Boolean).join(" · ")].filter(Boolean).join(", ");
  const inner = (
    <>
      <Text variant="buttonSmall" numberOfLines={1} style={styles.shrink}>
        {label}
      </Text>
      {detail ? (
        <Text variant="callout" tone="textSubtle" numberOfLines={1} style={styles.shrink}>
          {detail}
        </Text>
      ) : null}
      {onPress && !choice ? <Icon name={open ? "arrow-up01" : "arrow-down01"} size={14} tone="textFaint" /> : null}
    </>
  );
  const box = {
    minHeight: side,
    borderRadius: side / 2,
    paddingHorizontal: theme.space.lg,
    gap: theme.space.xs,
    borderColor: selected ? theme.color.text : open ? theme.color.borderStrong : theme.color.border,
  };
  if (!onPress)
    return (
      <View accessible accessibilityLabel={said} style={[styles.chip, box, { backgroundColor: theme.color.raised }]}>
        {inner}
      </View>
    );
  return (
    <Pressable
      accessibilityRole={choice ? "radio" : "button"}
      accessibilityLabel={said}
      accessibilityState={choice ? { checked: selected } : { expanded: !!open }}
      onPress={onPress}
      hitSlop={(theme.size.touch - side) / 2}
      style={({ pressed, hovered }: PressState) => [styles.chip, box, { backgroundColor: pressed || hovered || open || selected ? theme.color.fillSelected : theme.color.raised }]}
    >
      {inner}
    </Pressable>
  );
}

const styles = StyleSheet.create({
  // No wider than the row it is in: a long branch name is cut at its end.
  chip: { flexDirection: "row", alignItems: "center", maxWidth: "100%", borderWidth: StyleSheet.hairlineWidth },
  shrink: { flexShrink: 1 },
});
