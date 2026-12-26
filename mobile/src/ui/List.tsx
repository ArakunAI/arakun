import { Children, Fragment, type ReactNode } from "react";
import { Pressable, StyleSheet, Switch, View } from "react-native";

import { useTheme } from "../theme";
import { Icon, type IconName } from "./Icon";
import type { PressState } from "./pointer";
import { Text } from "./Text";

export interface GroupProps {
  /** The uppercase label over the box: "Computers". */
  label?: string;
  children: ReactNode;
}

/** Rows in one rounded box, with a label over it, as in Settings and Computers. */
export function Group({ label, children }: GroupProps) {
  const theme = useTheme();
  const rows = Children.toArray(children);
  return (
    <View style={{ gap: theme.space.md }}>
      {label ? (
        <Text variant="eyebrow" accessibilityRole="header" style={{ paddingHorizontal: theme.space.xs }}>
          {label}
        </Text>
      ) : null}
      <View
        style={[
          styles.box,
          { backgroundColor: theme.color.raised, borderColor: theme.color.borderSubtle, borderRadius: theme.radius.lg },
        ]}
      >
        {rows.map((row, i) => (
          <Fragment key={i}>
            {i ? <View style={[styles.line, { backgroundColor: theme.color.borderSubtle }]} /> : null}
            {row}
          </Fragment>
        ))}
      </View>
    </View>
  );
}

export interface RowProps {
  title: string;
  /** The line under the title. */
  detail?: string;
  /** What a setting is set to, at the end of the row: "Claude Code". */
  value?: string;
  icon?: IconName;
  /** Makes the row a button. */
  onPress?: () => void;
  /** Points onward: the row opens a page. */
  chevron?: boolean;
  /** Red, for a row that removes something. */
  danger?: boolean;
  /** What sits at the end: a small button, a state. */
  trailing?: ReactNode;
  /** One of a set of choices: a check at the end when it is the one picked. */
  selected?: boolean;
  /** Can't be picked now: faint, and no press. */
  disabled?: boolean;
}

/** One row in a `Group`. With `onPress` it is a button named by its title. */
export function Row({ title, detail, value, icon, onPress, chevron, danger, trailing, selected, disabled }: RowProps) {
  const theme = useTheme();
  const tone = danger ? "error" : "text";
  const inner = (
    <>
      {icon ? <Icon name={icon} size={20} tone={danger ? "error" : "textMuted"} /> : null}
      <View style={[styles.grow, { gap: theme.space.xxs }]}>
        <Text variant="bodyStrong" tone={tone}>
          {title}
        </Text>
        {detail ? (
          <Text variant="callout" tone="textSubtle">
            {detail}
          </Text>
        ) : null}
      </View>
      {value ? (
        <Text tone="textSubtle" numberOfLines={1} style={styles.value}>
          {value}
        </Text>
      ) : null}
      {trailing}
      {selected ? <Icon name="tick02" tone="accentInk" /> : null}
      {chevron ? <Icon name="arrow-right01" tone="textSubtle" /> : null}
    </>
  );
  const pad = { minHeight: theme.size.touch, paddingVertical: theme.space.lg, paddingHorizontal: theme.space.lg + theme.space.xxs, gap: theme.space.lg };
  if (!onPress) return <View style={[styles.row, pad]}>{inner}</View>;
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={[title, value, detail].filter(Boolean).join(", ")}
      accessibilityState={selected === undefined ? { disabled: !!disabled } : { selected, disabled: !!disabled }}
      disabled={disabled}
      onPress={onPress}
      style={({ pressed, hovered }: PressState) => [styles.row, styles.within, pad, (pressed || hovered) && { backgroundColor: theme.color.fillHover }, disabled && styles.faint]}
    >
      {inner}
    </Pressable>
  );
}

export interface ToggleProps {
  title: string;
  /** What turning it on does. */
  detail?: string;
  icon?: IconName;
  on: boolean;
  onChange: (on: boolean) => void;
  disabled?: boolean;
}

/** A row that turns one thing on or off. The whole row is the switch, not only the knob. */
export function Toggle({ title, detail, icon, on, onChange, disabled }: ToggleProps) {
  const theme = useTheme();
  const pad = { minHeight: theme.size.touch, paddingVertical: theme.space.lg, paddingHorizontal: theme.space.lg + theme.space.xxs, gap: theme.space.lg };
  return (
    <Pressable
      accessibilityRole="switch"
      accessibilityLabel={detail ? `${title}, ${detail}` : title}
      accessibilityState={{ checked: on, disabled: !!disabled }}
      disabled={disabled}
      onPress={() => onChange(!on)}
      style={({ pressed, hovered }: PressState) => [styles.row, styles.within, pad, (pressed || hovered) && { backgroundColor: theme.color.fillHover }, disabled && styles.faint]}
    >
      {icon ? <Icon name={icon} size={20} tone="textMuted" /> : null}
      <View style={[styles.grow, { gap: theme.space.xxs }]}>
        <Text variant="bodyStrong">{title}</Text>
        {detail ? (
          <Text variant="callout" tone="textSubtle">
            {detail}
          </Text>
        ) : null}
      </View>
      {/* Drawn only: the row above is what a screen reader and a tap reach. */}
      <Switch
        value={on}
        disabled={disabled}
        pointerEvents="none"
        accessibilityElementsHidden
        importantForAccessibility="no-hide-descendants"
        trackColor={{ false: theme.color.fillSelected, true: theme.color.accent }}
        thumbColor={theme.color.raised}
        ios_backgroundColor={theme.color.fillSelected}
      />
    </Pressable>
  );
}

const styles = StyleSheet.create({
  box: { borderWidth: StyleSheet.hairlineWidth, overflow: "hidden" },
  line: { height: StyleSheet.hairlineWidth },
  // The group cuts off what is drawn outside it, the focus ring too.
  within: { outlineOffset: -2 },
  row: { flexDirection: "row", alignItems: "center" },
  grow: { flex: 1, minWidth: 0 },
  // A long value gives way to the title, and is cut at its end.
  value: { flexShrink: 1, maxWidth: "60%" },
  faint: { opacity: 0.4 },
});
