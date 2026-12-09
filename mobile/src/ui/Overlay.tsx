import type { ReactNode } from "react";
import { Modal, StyleSheet, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { useTheme } from "../theme";
import { IconButton } from "./Button";
import { useReduceMotion } from "./motion";
import { Text } from "./Text";

export interface OverlayProps {
  open: boolean;
  /** Its heading, which also names it for screen readers. */
  title: string;
  /** A line under the title. */
  detail?: string;
  /** Close, Back on Android or Escape on the web. */
  onClose: () => void;
  /** Back on the left, for what reads as a step into the screen; Close on the right otherwise. */
  back?: boolean;
  /** The name of the way out, when "Back" or "Close" says too little. */
  closeLabel?: string;
  children: ReactNode;
}

/** The whole screen over the one under it, under a bar with its title and the way out. */
export function Overlay({ open, title, detail, onClose, back = false, closeLabel, children }: OverlayProps) {
  const theme = useTheme();
  const still = useReduceMotion();
  const out = back ? (
    <IconButton icon="arrow-left01" label={closeLabel ?? "Back"} onPress={onClose} />
  ) : (
    <IconButton icon="cancel01" label={closeLabel ?? "Close"} onPress={onClose} />
  );
  return (
    <Modal visible={open} animationType={still ? "none" : "slide"} onRequestClose={onClose} statusBarTranslucent>
      <SafeAreaView edges={["top", "bottom"]} style={[styles.page, { backgroundColor: theme.color.background }]}>
        <View
          aria-modal
          role="dialog"
          aria-label={title}
          onAccessibilityEscape={onClose}
          style={styles.page}
        >
          <View
            style={[
              styles.bar,
              {
                gap: theme.space.md,
                paddingHorizontal: theme.space.lg,
                paddingVertical: theme.space.md,
                borderBottomWidth: StyleSheet.hairlineWidth,
                borderBottomColor: theme.color.borderSubtle,
              },
            ]}
          >
            {back ? out : null}
            <View style={[styles.grow, { gap: theme.space.xxs }]}>
              <Text variant="headline" accessibilityRole="header" numberOfLines={1}>
                {title}
              </Text>
              {detail ? (
                <Text variant="callout" tone="textFaint" numberOfLines={1}>
                  {detail}
                </Text>
              ) : null}
            </View>
            {back ? null : out}
          </View>
          <View style={styles.page}>{children}</View>
        </View>
      </SafeAreaView>
    </Modal>
  );
}

const styles = StyleSheet.create({
  page: { flex: 1 },
  bar: { flexDirection: "row", alignItems: "center" },
  grow: { flex: 1, minWidth: 0 },
});
