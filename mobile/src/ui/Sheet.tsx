import { useEffect, useState, type ReactNode } from "react";
import { Animated, Modal, Pressable, ScrollView, StyleSheet, useWindowDimensions, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { useTheme } from "../theme";
import { Glass, useLiquidGlass } from "./Glass";
import { useReduceMotion } from "./motion";
import { Text } from "./Text";

// From this width a sheet is a card in the middle, as on the phone page:
// a tablet or a desktop browser has no thumb at the bottom edge.
const WIDE = 768;

export interface SheetProps {
  open: boolean;
  /** Its heading, which also names it for screen readers. */
  title: string;
  /** The scrim, Back on Android or Escape on the web closes it. */
  onClose: () => void;
  children: ReactNode;
}

/** A sheet over the screen, from the bottom, with the mobile sheet's corners. */
export function Sheet({ open, title, onClose, children }: SheetProps) {
  const theme = useTheme();
  const still = useReduceMotion();
  const insets = useSafeAreaInsets();
  const { width } = useWindowDimensions();
  const wide = width >= WIDE;
  const glass = useLiquidGlass();
  const corners = wide
    ? { borderRadius: theme.radius.xl }
    : { borderTopLeftRadius: theme.radius.mSheet, borderTopRightRadius: theme.radius.mSheet };
  const [rise] = useState(() => new Animated.Value(0));

  useEffect(() => {
    if (!open) return;
    rise.setValue(still ? 1 : 0);
    if (!still) Animated.timing(rise, { toValue: 1, duration: theme.motion.base, useNativeDriver: false }).start();
  }, [open, still, rise, theme.motion.base]);

  return (
    <Modal visible={open} transparent animationType={still ? "none" : "fade"} onRequestClose={onClose} statusBarTranslucent>
      <View style={[styles.frame, wide && styles.middle]}>
        <Pressable
          accessibilityRole="button"
          accessibilityLabel="Close"
          onPress={onClose}
          style={[StyleSheet.absoluteFill, { backgroundColor: theme.color.scrim }]}
        />
        <Animated.View
          aria-modal
          role="dialog"
          aria-label={title}
          // VoiceOver's escape gesture: the scrim is outside the dialog, where a screen reader does not go.
          onAccessibilityEscape={onClose}
          style={[
            styles.body,
            {
              // On iOS the glass behind it is the sheet; elsewhere this fill and edge are.
              backgroundColor: glass ? "transparent" : theme.color.sheet,
              borderColor: glass ? "transparent" : theme.color.border,
              paddingHorizontal: theme.space.xl,
              gap: theme.space.xl,
              opacity: rise,
              transform: [{ translateY: rise.interpolate({ inputRange: [0, 1], outputRange: [theme.space.xxl, 0] }) }],
            },
            wide
              ? { width: Math.min(width - theme.space.xxl * 2, 420), paddingBottom: theme.space.xl }
              : { paddingBottom: Math.max(insets.bottom, theme.space.lg) + theme.space.md },
            corners,
          ]}
        >
          {glass ? <Glass fill={theme.color.sheet} pointerEvents="none" style={[StyleSheet.absoluteFill, corners, styles.clip]} /> : null}
          {wide ? null : (
            <View
              style={[
                styles.grab,
                { backgroundColor: theme.color.borderStrong, borderRadius: theme.radius.sm, marginTop: theme.space.md },
              ]}
            />
          )}
          <Text variant="headline" accessibilityRole="header" style={wide && { marginTop: theme.space.xl }}>
            {title}
          </Text>
          <ScrollView contentContainerStyle={{ gap: theme.space.lg }}>{children}</ScrollView>
        </Animated.View>
      </View>
    </Modal>
  );
}

const styles = StyleSheet.create({
  frame: { flex: 1, justifyContent: "flex-end" },
  middle: { justifyContent: "center", alignItems: "center" },
  body: { maxHeight: "85%", borderWidth: StyleSheet.hairlineWidth },
  clip: { overflow: "hidden" },
  // The grabber is drawn at iOS's size.
  grab: { width: 38, height: 5, alignSelf: "center" },
});
