import { useEffect, useRef, useState, type ReactNode } from "react";
import { Animated, Easing, KeyboardAvoidingView, Modal, Pressable, ScrollView, StyleSheet, useWindowDimensions, View, type GestureResponderEvent } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { useTheme } from "../theme";
import { Glass, useLiquidGlass } from "./Glass";
import { feel } from "./haptics";
import { useReduceMotion } from "./motion";
import { Text } from "./Text";

// From this width a sheet is a card in the middle, as on the phone page:
// a tablet or a desktop browser has no thumb at the bottom edge.
const WIDE = 768;

// A drag starts once the finger has gone this far down, and further down than sideways.
const DRAG_STARTS = 6;
// Let go this fast (points per ms), a short drag closes too: a flick.
const FLICK = 0.6;
// A flick still has to have moved: a tap that slipped closes nothing.
const FLICK_MOVED = 24;

/** Whether a sheet `height` tall, let go `dy` down at `vy` points per ms, closes or settles back. */
export function closesOnRelease(dy: number, vy: number, height: number): boolean {
  if (dy <= 0) return false;
  return dy > height / 3 || (vy > FLICK && dy > FLICK_MOVED);
}

/**
 * What a view needs to be dragged down by a finger or a mouse: `move` with how
 * far it has gone, then `release` with that and its speed in points per ms,
 * or `cancel` when the system takes the touch away. A drag starts once it has
 * gone further down than sideways, so a tap or a scroll across is left alone.
 */
function useDragDown(on: { move: (dy: number) => void; release: (dy: number, vy: number) => void; cancel: () => void }) {
  const from = useRef({ x: 0, y: 0 });
  const last = useRef({ y: 0, t: 0, vy: 0 });
  return {
    // Every touch passes here first: where it began, taking nothing yet.
    onStartShouldSetResponderCapture: (e: GestureResponderEvent) => {
      const { pageX, pageY, timestamp } = e.nativeEvent;
      from.current = { x: pageX, y: pageY };
      last.current = { y: pageY, t: timestamp, vy: 0 };
      return false;
    },
    onMoveShouldSetResponder: (e: GestureResponderEvent) => {
      const dy = e.nativeEvent.pageY - from.current.y;
      return dy > DRAG_STARTS && dy > Math.abs(e.nativeEvent.pageX - from.current.x);
    },
    onResponderMove: (e: GestureResponderEvent) => {
      const { pageY, timestamp } = e.nativeEvent;
      const dt = timestamp - last.current.t;
      if (dt > 0) last.current = { y: pageY, t: timestamp, vy: (pageY - last.current.y) / dt };
      on.move(pageY - from.current.y);
    },
    onResponderRelease: (e: GestureResponderEvent) => on.release(e.nativeEvent.pageY - from.current.y, last.current.vy),
    onResponderTerminationRequest: () => true,
    onResponderTerminate: on.cancel,
  };
}

export interface SheetProps {
  open: boolean;
  /** Its heading, which also names it for screen readers. */
  title: string;
  /** The scrim, a drag down, Back on Android or Escape on the web closes it. */
  onClose: () => void;
  children: ReactNode;
}

/**
 * A sheet over the screen, with the mobile sheet's corners. It slides up from
 * the bottom edge, follows a finger that drags it down and closes when let go
 * past a third of its height, and stays above the keyboard.
 */
export function Sheet({ open, title, onClose, children }: SheetProps) {
  const theme = useTheme();
  const still = useReduceMotion();
  const insets = useSafeAreaInsets();
  const { width, height: windowHeight } = useWindowDimensions();
  const wide = width >= WIDE;
  const glass = useLiquidGlass();
  const corners = wide
    ? { borderRadius: theme.radius.xl }
    : { borderTopLeftRadius: theme.radius.mSheet, borderTopRightRadius: theme.radius.mSheet };
  // 0 below the bottom edge, 1 in place.
  const [rise] = useState(() => new Animated.Value(0));
  // How far a finger has pulled it down, in points.
  const [drag] = useState(() => new Animated.Value(0));
  // Its own height once laid out; the window's until then, which is at least as far.
  const [tall, setTall] = useState(0);
  const far = tall || windowHeight;
  // Whether what is in it is taller than its room, and so scrolls.
  const [room, setRoom] = useState(0);
  const [content, setContent] = useState(0);
  const scrolls = content > room + 1;

  useEffect(() => {
    if (!open) return;
    drag.setValue(0);
    rise.setValue(still || wide ? 1 : 0);
    if (!still && !wide) Animated.timing(rise, { toValue: 1, duration: theme.motion.base, easing: Easing.out(Easing.cubic), useNativeDriver: false }).start();
  }, [open, still, wide, rise, drag, theme.motion.base]);

  const settle = () => {
    if (!still) Animated.timing(drag, { toValue: 0, duration: theme.motion.fast, easing: Easing.out(Easing.cubic), useNativeDriver: false }).start();
  };
  // Whether the drag is past the point where letting go closes it: felt once, on the way down.
  const past = useRef(false);
  const pull = useDragDown({
    move: (dy) => {
      const over = closesOnRelease(dy, 0, far);
      if (over && !past.current) feel("soft");
      past.current = over;
      // With Reduce Motion the sheet holds still under the finger; letting go still closes it.
      if (!still) drag.setValue(Math.max(0, dy));
    },
    release: (dy, vy) => {
      past.current = false;
      if (!closesOnRelease(dy, vy, far)) return settle();
      if (still) return onClose();
      // The rest of the way down, then gone.
      Animated.timing(drag, { toValue: far, duration: theme.motion.fast, easing: Easing.in(Easing.quad), useNativeDriver: false }).start(() => onClose());
    },
    cancel: () => {
      past.current = false;
      settle();
    },
  });
  // A card in a wide window does not drag: it has no edge to go back to.
  const grip = wide ? undefined : pull;

  const down = Animated.add(rise.interpolate({ inputRange: [0, 1], outputRange: [far, 0] }), drag);
  return (
    <Modal visible={open} transparent animationType={still ? "none" : "fade"} onRequestClose={onClose} statusBarTranslucent>
      {/* It pads by what the keyboard covers, so nothing is added where the window makes room itself. */}
      <KeyboardAvoidingView behavior="padding" style={[styles.frame, wide && styles.middle]}>
        {/* The dimming goes as the sheet is pulled away. */}
        <Animated.View style={[StyleSheet.absoluteFill, { opacity: drag.interpolate({ inputRange: [0, far], outputRange: [1, 0], extrapolate: "clamp" }) }]}>
          <Pressable
            accessibilityRole="button"
            accessibilityLabel="Close"
            onPress={onClose}
            style={[StyleSheet.absoluteFill, { backgroundColor: theme.color.scrim }]}
          />
        </Animated.View>
        <Animated.View
          aria-modal
          role="dialog"
          aria-label={title}
          // VoiceOver's escape gesture: the scrim is outside the dialog, where a screen reader does not go.
          onAccessibilityEscape={onClose}
          onLayout={(e) => setTall(e.nativeEvent.layout.height)}
          style={[
            styles.body,
            {
              // On iOS the glass behind it is the sheet; elsewhere this fill and edge are.
              backgroundColor: glass ? "transparent" : theme.color.sheet,
              borderColor: glass ? "transparent" : theme.color.border,
              paddingHorizontal: theme.space.xl,
              transform: [{ translateY: down }],
            },
            wide
              ? { width: Math.min(width - theme.space.xxl * 2, 420), paddingBottom: theme.space.xl }
              : { paddingBottom: Math.max(insets.bottom, theme.space.lg) + theme.space.md },
            corners,
          ]}
        >
          {glass ? <Glass fill={theme.color.sheet} pointerEvents="none" style={[StyleSheet.absoluteFill, corners, styles.clip]} /> : null}
          {/* The grabber and the title: what a finger takes hold of, also when what is under them scrolls. */}
          <View testID="sheet-grip" {...grip} style={{ gap: theme.space.xl, paddingBottom: theme.space.xl }}>
            {wide ? null : (
              <View
                aria-hidden
                style={[
                  styles.grab,
                  { backgroundColor: theme.color.borderStrong, borderRadius: theme.radius.sm, marginTop: theme.space.md },
                ]}
              />
            )}
            <Text variant="headline" accessibilityRole="header" style={wide && { marginTop: theme.space.xl }}>
              {title}
            </Text>
          </View>
          {/* While it all fits, a drag anywhere in it pulls the sheet; once it scrolls, a drag there scrolls. */}
          <View {...(scrolls ? undefined : grip)} style={styles.rest}>
            <ScrollView
              scrollEnabled={scrolls}
              keyboardShouldPersistTaps="handled"
              onLayout={(e) => setRoom(e.nativeEvent.layout.height)}
              onContentSizeChange={(_w, h) => setContent(h)}
              contentContainerStyle={{ gap: theme.space.lg }}
            >
              {children}
            </ScrollView>
          </View>
        </Animated.View>
      </KeyboardAvoidingView>
    </Modal>
  );
}

const styles = StyleSheet.create({
  frame: { flex: 1, justifyContent: "flex-end" },
  middle: { justifyContent: "center", alignItems: "center" },
  body: { maxHeight: "85%", borderWidth: StyleSheet.hairlineWidth },
  rest: { flexShrink: 1 },
  clip: { overflow: "hidden" },
  // The grabber is drawn at iOS's size.
  grab: { width: 38, height: 5, alignSelf: "center" },
});
