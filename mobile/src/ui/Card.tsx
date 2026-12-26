import type { ReactNode } from "react";
import { Pressable, StyleSheet, View } from "react-native";

import { useTheme } from "../theme";
import type { PressState } from "./pointer";

export interface CardProps {
  children: ReactNode;
  /** `needsYou` outlines it in amber: the one card that waits on the person. */
  tone?: "plain" | "needsYou";
  /** Makes the card a button. */
  onPress?: () => void;
  /** Its name for screen readers when it is a button; its words are read when left out. */
  label?: string;
}

/** A raised box with rounded corners: a session in the list, a permission asked. */
export function Card({ children, tone = "plain", onPress, label }: CardProps) {
  const theme = useTheme();
  const face = {
    backgroundColor: theme.color.raised,
    borderColor: tone === "needsYou" ? theme.color.accent : theme.color.borderSubtle,
    borderRadius: theme.radius.lg,
    paddingVertical: theme.space.md,
    paddingHorizontal: theme.space.lg,
    gap: theme.space.xxs,
    minHeight: theme.size.touch,
  };
  if (!onPress) return <View style={[styles.card, face]}>{children}</View>;
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      onPress={onPress}
      style={({ pressed, hovered }: PressState) => [styles.card, face, hovered && { backgroundColor: theme.color.fillSelected }, pressed && { backgroundColor: theme.color.fillHover }]}
    >
      {children}
    </Pressable>
  );
}

const styles = StyleSheet.create({
  card: { borderWidth: 1 },
});
