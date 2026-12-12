// Over the composer: the prompts the computer holds until the running turn
// ends. Each can be taken back into the box to change or drop. After a Stop
// the queue waits paused, and Resume lets it go again.

import { StyleSheet, View } from "react-native";

import type { Session } from "../../lib/model";
import { useTheme } from "../../theme";
import { Button, Text } from "../../ui";

export interface QueueProps {
  session: Session;
  /** Takes prompt `index` out of the queue, with its text. */
  onTakeBack: (index: number, text: string) => void;
  onResume: () => void;
}

export function Queue({ session: s, onTakeBack, onResume }: QueueProps) {
  const theme = useTheme();
  const queue = s.queue ?? [];
  if (!queue.length) return null;
  const paused = !!s.queue_paused;
  return (
    <View
      accessibilityLabel="Queued prompts"
      style={{
        marginHorizontal: theme.space.xl,
        marginBottom: theme.space.sm,
        padding: theme.space.md,
        gap: theme.space.xs,
        borderRadius: theme.radius.lg,
        borderWidth: StyleSheet.hairlineWidth,
        borderColor: theme.color.borderSubtle,
        backgroundColor: theme.color.raised,
      }}
    >
      <View style={[styles.row, { gap: theme.space.md }]}>
        <Text variant="eyebrow">{paused ? "Paused" : "Queued"}</Text>
        <Text variant="caption" tone="textSubtle" style={styles.grow}>
          {paused ? "Waits until you resume" : "Sends when this turn ends"}
        </Text>
        {paused ? <Button label="Resume" small kind="outline" onPress={onResume} /> : null}
      </View>
      {queue.map((text, i) => (
        <View key={`${i}:${text}`} style={[styles.row, { gap: theme.space.md }]}>
          <Text variant="callout" numberOfLines={2} style={styles.grow}>
            {text}
          </Text>
          <Button label="Take back" accessibilityLabel={`Take back: ${text}`} small kind="ghost" onPress={() => onTakeBack(i, text)} />
        </View>
      ))}
    </View>
  );
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "center" },
  grow: { flex: 1, minWidth: 0 },
});
