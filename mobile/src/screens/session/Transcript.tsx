// The transcript: an inverted list, so the newest entry sits at the bottom
// and earlier ones load in above without moving what is on screen. While it
// is at the end it stays there as the agent writes; scrolled up, it says how
// many new entries came and goes back down on a tap.

import { forwardRef, memo, useCallback, useEffect, useImperativeHandle, useMemo, useRef, useState, type ReactNode } from "react";
import { FlatList, Pressable, StyleSheet, View, type NativeScrollEvent, type NativeSyntheticEvent } from "react-native";

import type { Entry, Session } from "../../lib/model";
import { agentName } from "../../lib/places";
import { useTheme } from "../../theme";
import { Icon, Text, type PressState } from "../../ui";
import { EntryRow, isStep, turnEdits, type Edits, type Folds } from "./Entry";

/** This close to the end still counts as at the end. */
export const END_SLACK = 24;

export interface TranscriptHandle {
  scrollToEnd(): void;
}

export interface TranscriptProps {
  session: Session;
  loadingOlder: boolean;
  onLoadOlder: () => void;
  /** What was sent and the computer has not shown yet, under the last entry. */
  pending: ReactNode;
  /** A message of yours was held: offer to keep it as a shortcut. */
  onHoldBubble: (text: string) => void;
  /** The space left and right of the entries, inside what scrolls, so the wheel works there too. */
  gutter?: number;
}

interface Item {
  abs: number;
  e: Entry;
  who: string;
  step: boolean;
  edits: Edits | null;
}

/** The entries newest first, as the inverted list draws them bottom up. */
function items(s: Session): Item[] {
  const out: Item[] = [];
  for (let i = s.entries.length - 1; i >= 0; i--) {
    const e = s.entries[i];
    const prev = s.entries[i - 1];
    // What comes first after your words carries who is talking.
    const lead = e.type !== "user" && prev?.type === "user";
    out.push({
      abs: s.from + i,
      e,
      who: lead ? (s.agent ? agentName(s.agent) : "Agent") : "",
      step: isStep(e) && isStep(prev),
      edits: e.type === "user" && e.elapsed_ms ? turnEdits(s.entries, i) : null,
    });
  }
  return out;
}

const List = forwardRef<TranscriptHandle, TranscriptProps>(function List({ session: s, loadingOlder, onLoadOlder, pending, onHoldBubble, gutter = 0 }, ref) {
  const theme = useTheme();
  const list = useRef<FlatList<Item>>(null);
  const data = useMemo(() => items(s), [s]);
  // Which folds are open, by entry: kept here, so an entry keeps them when it
  // scrolls away and when earlier entries load above it (#2348).
  const [folds, setFolds] = useState<Record<number, Record<number, boolean>>>({});
  const onFold = useCallback((abs: number, k: number, open: boolean) => setFolds((all) => ({ ...all, [abs]: { ...all[abs], [k]: open } })), []);
  const foldsOf = useRef(new Map<number, Folds>());
  const foldsFor = (abs: number): Folds => {
    const open = folds[abs];
    const had = foldsOf.current.get(abs);
    if (had && had.open === open) return had;
    const made = { open, onFold: (k: number, o: boolean) => onFold(abs, k, o) };
    foldsOf.current.set(abs, made);
    return made;
  };

  const atEnd = useRef(true);
  const [unseen, setUnseen] = useState(0);
  const end = s.from + s.entries.length;
  const lastEnd = useRef(end);
  useEffect(() => {
    if (end > lastEnd.current && !atEnd.current) setUnseen((n) => n + end - lastEnd.current);
    lastEnd.current = end;
  }, [end]);

  const scrollToEnd = useCallback(() => {
    atEnd.current = true;
    setUnseen(0);
    list.current?.scrollToOffset({ offset: 0, animated: true });
  }, []);
  useImperativeHandle(ref, () => ({ scrollToEnd }), [scrollToEnd]);

  const onScroll = (ev: NativeSyntheticEvent<NativeScrollEvent>) => {
    // Inverted: the end is offset 0.
    atEnd.current = ev.nativeEvent.contentOffset.y <= END_SLACK;
    if (atEnd.current) setUnseen(0);
  };
  const older = () => {
    if (s.from > 0 && !loadingOlder) onLoadOlder();
  };

  return (
    <View style={styles.grow}>
      <FlatList
        ref={list}
        testID="transcript"
        inverted
        contentContainerStyle={{ paddingHorizontal: gutter }}
        data={data}
        extraData={folds}
        keyExtractor={(it) => String(it.abs)}
        renderItem={({ item }) => <EntryRow e={item.e} who={item.who} step={item.step} edits={item.edits} folds={foldsFor(item.abs)} onHold={onHoldBubble} />}
        // Inverted, the header is at the bottom and the footer at the top.
        ListHeaderComponent={<View style={{ paddingBottom: theme.space.lg }}>{pending}</View>}
        ListFooterComponent={s.from > 0 ? <Older from={s.from} loading={loadingOlder} onLoad={older} /> : undefined}
        onEndReached={older}
        onEndReachedThreshold={1.5}
        onScroll={onScroll}
        scrollEventThrottle={64}
        // Scrolled up, what is read stays put while new entries come below.
        maintainVisibleContentPosition={{ minIndexForVisible: 0, autoscrollToTopThreshold: END_SLACK }}
        keyboardDismissMode="interactive"
        keyboardShouldPersistTaps="handled"
      />
      {unseen > 0 ? (
        <Pressable
          accessibilityRole="button"
          accessibilityLabel={`${unseen} new, go to the end`}
          onPress={scrollToEnd}
          style={({ hovered }: PressState) => [
            styles.pill,
            {
              bottom: theme.space.md,
              gap: theme.space.xs,
              paddingHorizontal: theme.space.lg,
              minHeight: theme.size.toolbar,
              borderRadius: theme.radius.xl,
              backgroundColor: hovered ? theme.color.fillSelected : theme.color.raised,
              borderColor: theme.color.border,
            },
          ]}
        >
          <Icon name="arrow-down01" size={14} />
          <Text variant="buttonSmall">{`${unseen} new`}</Text>
        </Pressable>
      ) : null}
    </View>
  );
});

/** Over the first entry loaded: how many came before it, and a way to load them. */
function Older({ from, loading, onLoad }: { from: number; loading: boolean; onLoad: () => void }) {
  const theme = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={loading ? "Loading earlier entries" : `Load ${from} earlier`}
      accessibilityState={{ busy: loading }}
      disabled={loading}
      onPress={onLoad}
      style={({ hovered }: PressState) => [styles.center, { minHeight: theme.size.touch }, hovered && { opacity: 0.7 }]}
    >
      <Text variant="caption" tone="textFaint">
        {loading ? "Loading…" : `${from} earlier`}
      </Text>
    </Pressable>
  );
}

/** Drawn again only when its props change, not on every key typed in the box. */
export const Transcript = memo(List);

const styles = StyleSheet.create({
  grow: { flex: 1 },
  center: { alignItems: "center", justifyContent: "center" },
  pill: { position: "absolute", alignSelf: "center", flexDirection: "row", alignItems: "center", borderWidth: StyleSheet.hairlineWidth },
});
