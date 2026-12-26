import { ActivityIndicator, Pressable, StyleSheet, View } from "react-native";

import { useTheme, type Colors, type Theme } from "../theme";
import { Glass, useLiquidGlass } from "./Glass";
import { Icon, type IconName } from "./Icon";
import type { PressState } from "./pointer";
import { Text } from "./Text";

/**
 * `primary` is a view's one main action, in amber. `outline` and `ghost` are
 * the rest; `danger` is for what removes or stops something.
 */
export type ButtonKind = "primary" | "outline" | "ghost" | "danger";

export interface ButtonProps {
  label: string;
  onPress: () => void;
  kind?: ButtonKind;
  /** Shorter, for a row or a card; still a full touch target. */
  small?: boolean;
  /** An icon before the label. */
  icon?: IconName;
  disabled?: boolean;
  /** Work the button started is under way: a spinner in place of the icon, and no second press. */
  busy?: boolean;
  /** What a screen reader says in place of `label`, where several buttons have the same words: "Retry: run the tests". */
  accessibilityLabel?: string;
}

function look(theme: Theme, kind: ButtonKind): { fill: string; ink: keyof Colors; edge?: string } {
  switch (kind) {
    case "primary":
      return { fill: theme.color.accent, ink: "onAccent" };
    case "outline":
      return { fill: theme.color.raised, ink: "text", edge: theme.color.border };
    case "ghost":
      return { fill: "transparent", ink: "textMuted" };
    case "danger":
      return { fill: theme.color.raised, ink: "error", edge: theme.color.border };
  }
}

/** A button with words on it, as the phone page draws `.btn`. */
export function Button({ label, onPress, kind = "primary", small, icon, disabled, busy, accessibilityLabel }: ButtonProps) {
  const theme = useTheme();
  const { fill, ink, edge } = look(theme, kind);
  const height = small ? theme.size.toolbar : theme.size.touch;
  // A small button keeps a 44-point target around its smaller face.
  const slop = (theme.size.touch - height) / 2;
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={accessibilityLabel ?? label}
      accessibilityState={{ disabled: !!disabled, busy: !!busy }}
      disabled={disabled || busy}
      onPress={onPress}
      hitSlop={slop > 0 ? slop : undefined}
      style={({ pressed, hovered }: PressState) => [
        styles.base,
        {
          minHeight: height,
          paddingHorizontal: small ? theme.space.lg : theme.space.xl,
          borderRadius: theme.radius.md,
          backgroundColor: kind === "ghost" ? (pressed || hovered ? theme.color.fillHover : fill) : kind !== "primary" && hovered ? theme.color.fillSelected : fill,
          borderColor: edge ?? "transparent",
          gap: theme.space.md,
        },
        kind === "primary" && hovered && styles.hovered,
        disabled && styles.disabled,
        pressed && kind !== "ghost" && styles.pressed,
      ]}
    >
      {busy ? (
        <ActivityIndicator size="small" color={theme.color[ink]} />
      ) : icon ? (
        <Icon name={icon} size={small ? 14 : 16} tone={ink} />
      ) : null}
      <Text variant={small ? "buttonSmall" : "button"} tone={ink}>
        {label}
      </Text>
    </Pressable>
  );
}

export interface IconButtonProps {
  icon: IconName;
  /** What it does, for screen readers and a long press: "Back", "Close". */
  label: string;
  onPress: () => void;
  disabled?: boolean;
  /** The one main action of its bar, in amber: Send in the message box. */
  primary?: boolean;
  /** Held, it does more; `holdLabel` names that for a screen reader, which gets it as an action of the button. */
  onLongPress?: () => void;
  holdLabel?: string;
}

/** A round button with only an icon, as in a page header; glass on iOS, as the system's own. */
export function IconButton({ icon, label, onPress, disabled, primary, onLongPress, holdLabel }: IconButtonProps) {
  const theme = useTheme();
  const glass = useLiquidGlass();
  const side = theme.size.bar;
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      accessibilityState={{ disabled: !!disabled }}
      disabled={disabled}
      onPress={onPress}
      onLongPress={onLongPress}
      accessibilityActions={onLongPress ? [{ name: "longpress", label: holdLabel }] : undefined}
      onAccessibilityAction={(e) => e.nativeEvent.actionName === "longpress" && onLongPress?.()}
      hitSlop={(theme.size.touch - side) / 2}
      // The main action stays easy to find while it is off.
      style={({ pressed, hovered }: PressState) => [{ width: side, height: side }, primary && hovered && styles.hovered, disabled && (primary ? styles.disabled : styles.faint), primary && pressed && styles.pressed]}
    >
      {({ pressed, hovered }: PressState) => (
        <Glass
          interactive
          fill={primary ? theme.color.accent : pressed || hovered ? theme.color.fillSelected : theme.color.raised}
          tint={primary ? theme.color.accent : undefined}
          style={[
            styles.round,
            styles.face,
            { borderRadius: side / 2, borderColor: glass ? "transparent" : primary ? theme.color.accent : theme.color.borderSubtle },
          ]}
        >
          <Icon name={icon} size={18} tone={primary ? "onAccent" : undefined} />
        </Glass>
      )}
    </Pressable>
  );
}

// How long the + is held for its menu, as on the phone page.
const HOLD_MS = 420;

export interface FabProps {
  icon: IconName;
  /** What it does, for screen readers: "New session". */
  label: string;
  onPress: () => void;
  /** A hold, for a menu of shortcuts. */
  onLongPress?: () => void;
  disabled?: boolean;
}

/**
 * The floating button at the bottom right of a list, within reach of the
 * thumb (docs/design.md "Navigation on mobile"). Its parent places it.
 */
export function Fab({ icon, label, onPress, onLongPress, disabled }: FabProps) {
  const theme = useTheme();
  const glass = useLiquidGlass();
  // 56, the phone page's +.
  const side = theme.size.touch + theme.space.md + theme.space.xs;
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      accessibilityState={{ disabled: !!disabled }}
      accessibilityActions={onLongPress ? [{ name: "longpress", label: "Show places" }] : undefined}
      onAccessibilityAction={(e) => e.nativeEvent.actionName === "longpress" && onLongPress?.()}
      disabled={disabled}
      onPress={onPress}
      onLongPress={onLongPress}
      // Shorter than "Hold to allow": this hold opens a menu, it confirms nothing.
      delayLongPress={HOLD_MS}
      style={({ pressed, hovered }: PressState) => [
        { width: side, height: side, borderRadius: theme.radius.xl },
        // Glass lifts itself off the content; the solid + needs the shadow.
        !glass && [styles.lifted, { shadowColor: theme.color.scrim }],
        hovered && styles.hovered,
        pressed && !glass && styles.pressed,
        disabled && styles.fabOff,
      ]}
    >
      {/* The one main action keeps its amber, as a tint in the glass. */}
      <Glass
        interactive
        fill={theme.color.accent}
        tint={theme.color.accent}
        style={[styles.round, styles.face, { borderRadius: theme.radius.xl, borderColor: glass ? "transparent" : theme.color.accent }]}
      >
        <Icon name={icon} size={24} tone="onAccent" />
      </Glass>
    </Pressable>
  );
}

/** Work inside a control or a loading row: the system's spinner, in the working blue. */
export function Spinner() {
  const theme = useTheme();
  return (
    <View accessible={false} aria-hidden>
      <ActivityIndicator size="small" color={theme.color.link} />
    </View>
  );
}

const styles = StyleSheet.create({
  base: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "center",
    borderWidth: StyleSheet.hairlineWidth,
  },
  round: { alignItems: "center", justifyContent: "center", borderWidth: StyleSheet.hairlineWidth },
  face: { flex: 1, overflow: "hidden" },
  disabled: { opacity: 0.4 },
  faint: { opacity: 0.25 },
  hovered: { opacity: 0.92 },
  pressed: { opacity: 0.85 },
  fabOff: { opacity: 0.35, shadowOpacity: 0, elevation: 0 },
  // The phone page's shadow: 0 8px 24px in the scrim color.
  lifted: { shadowOpacity: 1, shadowRadius: 12, shadowOffset: { width: 0, height: 8 }, elevation: 6 },
});
