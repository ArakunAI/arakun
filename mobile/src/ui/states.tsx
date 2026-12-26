// The empty, loading, error and offline states of docs/design.md "Patterns",
// one look for every screen.

import * as Clipboard from "expo-clipboard";
import { useEffect, useState } from "react";
import { AccessibilityInfo, Pressable, StyleSheet, View } from "react-native";

import { useTheme } from "../theme";
import { Button, Spinner } from "./Button";
import { Icon, type IconName } from "./Icon";
import { Mascot } from "./mascot/Mascot";
import type { PressState } from "./pointer";
import { StatusMark } from "./Status";
import { Text } from "./Text";
import { toast } from "./toast";

// Most reads finish within this; a spinner that flashes reads as a glitch.
export const LOADING_DELAY_MS = 400;

export interface EmptyProps {
  /** What is missing: "No sessions yet". */
  title: string;
  /** How to add one, in one line. */
  hint?: string;
  /** At most one button. */
  action?: { label: string; onPress: () => void };
  /** An icon in place of the raccoon. */
  icon?: IconName;
}

/** A list or page with nothing in it yet. A search with no results says what found nothing, with no button. */
export function Empty({ title, hint, action, icon }: EmptyProps) {
  const theme = useTheme();
  return (
    <View style={[styles.center, { gap: theme.space.md, padding: theme.space.xxl }]}>
      {icon ? <Icon name={icon} size={28} tone="textFaint" /> : <Mascot decorative />}
      <Text variant="headline" accessibilityRole="header" style={styles.middle}>
        {title}
      </Text>
      {hint ? (
        <Text variant="callout" tone="textFaint" style={styles.middle}>
          {hint}
        </Text>
      ) : null}
      {action ? (
        <View style={{ marginTop: theme.space.xs }}>
          <Button label={action.label} onPress={action.onPress} />
        </View>
      ) : null}
    </View>
  );
}

export interface LoadingProps {
  /** What is being read, as a verb: "Reading sessions". */
  what: string;
  hint?: string;
}

/** Nothing for the first 400 ms, then a spinner and what is being read. */
export function Loading({ what, hint }: LoadingProps) {
  const theme = useTheme();
  const [late, setLate] = useState(false);
  useEffect(() => {
    const t = setTimeout(() => setLate(true), LOADING_DELAY_MS);
    return () => clearTimeout(t);
  }, []);
  if (!late) return <View style={{ padding: theme.space.xl }} />;
  return (
    <View
      accessible
      accessibilityRole="progressbar"
      accessibilityLabel={what}
      accessibilityState={{ busy: true }}
      accessibilityLiveRegion="polite"
      style={{ padding: theme.space.xl, gap: theme.space.sm }}
    >
      <View style={[styles.row, { gap: theme.space.md }]}>
        <Spinner />
        <Text tone="textSubtle">{what}</Text>
      </View>
      {hint ? (
        <Text variant="callout" tone="textFaint">
          {hint}
        </Text>
      ) : null}
    </View>
  );
}

export interface FailedProps {
  /** What failed, in plain words: "Couldn't read the sessions". */
  title: string;
  /** Why, when it is known, in one line. */
  why?: string;
  onRetry?: () => void;
  /** "Try again" when left out. */
  retryLabel?: string;
  /** Output or a code, folded under Details, in mono, with Copy. */
  details?: string;
}

/** What failed, why, and the next step. Never only a code. */
export function Failed({ title, why, onRetry, retryLabel = "Try again", details }: FailedProps) {
  const theme = useTheme();
  const [open, setOpen] = useState(false);
  // The web reads the alert role; iOS and Android need to be told.
  const said = [title, why].filter(Boolean).join(". ");
  useEffect(() => AccessibilityInfo.announceForAccessibility(said), [said]);
  const copy = () => {
    Clipboard.setStringAsync(details ?? "").then(
      () => toast("Copied"),
      () => toast("Couldn't copy"),
    );
  };
  return (
    <View accessibilityRole="alert" style={[styles.center, { gap: theme.space.md, padding: theme.space.xxl }]}>
      <Icon name="alert-circle" size={20} tone="error" />
      <Text variant="headline" accessibilityRole="header" style={styles.middle}>
        {title}
      </Text>
      {why ? (
        <Text variant="callout" tone="textSubtle" style={styles.middle}>
          {why}
        </Text>
      ) : null}
      {onRetry ? (
        <View style={{ marginTop: theme.space.xs }}>
          <Button label={retryLabel} onPress={onRetry} kind="outline" />
        </View>
      ) : null}
      {details ? (
        <View style={[styles.details, { gap: theme.space.sm }]}>
          <Pressable
            accessibilityRole="button"
            accessibilityLabel="Details"
            accessibilityState={{ expanded: open }}
            onPress={() => setOpen(!open)}
            style={({ hovered }: PressState) => [styles.row, styles.middleRow, { minHeight: theme.size.touch, gap: theme.space.xs }, hovered && { opacity: 0.7 }]}
          >
            <Text variant="callout" tone="textSubtle">
              Details
            </Text>
            <Icon name={open ? "arrow-up01" : "arrow-down01"} size={14} tone="textSubtle" />
          </Pressable>
          {open ? (
            <>
              <View
                style={{
                  backgroundColor: theme.color.sunk,
                  borderColor: theme.color.borderSubtle,
                  borderWidth: StyleSheet.hairlineWidth,
                  borderRadius: theme.radius.md,
                  paddingVertical: theme.space.md,
                  paddingHorizontal: theme.space.lg,
                }}
              >
                <Text variant="code" tone="textMuted" selectable>
                  {details}
                </Text>
              </View>
              <View style={styles.start}>
                <Button label="Copy" icon="copy01" kind="ghost" small onPress={copy} />
              </View>
            </>
          ) : null}
        </View>
      ) : null}
    </View>
  );
}

export interface OfflineBannerProps {
  /** What cannot be reached and since when: "Offline since 14:02". Empty or left out hides it. */
  line?: string;
  /** What it means here, in one line. */
  note?: string;
}

/**
 * At the top of a screen while the computer or the relay can't be reached.
 * What is below stays as it was; the banner goes once `line` is empty.
 */
export function OfflineBanner({ line, note }: OfflineBannerProps) {
  const theme = useTheme();
  useEffect(() => {
    if (line) AccessibilityInfo.announceForAccessibility(line);
  }, [line]);
  // The live region stays, so a screen reader hears the banner come and go.
  return (
    <View accessibilityLiveRegion="polite" accessibilityRole={line ? "alert" : undefined}>
      {line ? (
        <View
          style={[
            styles.row,
            {
              gap: theme.space.md,
              paddingVertical: theme.space.md,
              paddingHorizontal: theme.space.xl,
              backgroundColor: theme.color.raised,
              borderBottomColor: theme.color.border,
              borderBottomWidth: StyleSheet.hairlineWidth,
            },
          ]}
        >
          <StatusMark state="needsYou" />
          <View style={styles.grow}>
            <Text variant="bodyStrong">{line}</Text>
            {note ? (
              <Text variant="callout" tone="textSubtle">
                {note}
              </Text>
            ) : null}
          </View>
        </View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  center: { flex: 1, alignItems: "center", justifyContent: "center" },
  middle: { textAlign: "center" },
  row: { flexDirection: "row", alignItems: "center" },
  middleRow: { justifyContent: "center" },
  details: { alignSelf: "stretch" },
  start: { alignItems: "flex-start" },
  grow: { flex: 1, minWidth: 0 },
});
