// The top line of a card that asks something: the amber mark, what it is,
// and, on a card that folds, what it asks while folded and a chevron.

import type { ReactNode } from "react";
import { Pressable, StyleSheet, View } from "react-native";

import { useTheme } from "../../theme";
import { Icon, StatusMark, Text, type PressState } from "../../ui";

export interface AskHeadProps {
  /** "Asks permission", "Question", "Secret". */
  label: string;
  /** What it asks, shown on one line while the card is folded. */
  peek?: string;
  /** Next to the label, before the peek: the tool's kind. */
  tag?: string;
  /** At the end of the line: "1 of 3", "Stays out of the transcript". */
  end?: ReactNode;
  /** Given with onFold: the line is a button that folds the card. */
  folded?: boolean;
  onFold?: () => void;
}

export function AskHead({ label, peek, tag, end, folded, onFold }: AskHeadProps) {
  const theme = useTheme();
  const line = (
    <>
      <StatusMark state="needsYou" />
      <Text variant="eyebrow" tone="attention">
        {label}
      </Text>
      {tag ? (
        <Text variant="caption" tone="textSubtle">
          {tag}
        </Text>
      ) : null}
      <View style={styles.grow}>
        {folded && peek ? (
          <Text variant="callout" tone="textMuted" numberOfLines={1}>
            {peek}
          </Text>
        ) : null}
      </View>
      {end}
    </>
  );
  const style = [styles.line, { gap: theme.space.md, minHeight: theme.size.toolbar }];
  if (!onFold) return <View style={style}>{line}</View>;
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={peek ? `${label}: ${peek}` : label}
      accessibilityState={{ expanded: !folded }}
      onPress={onFold}
      hitSlop={theme.space.md}
      style={({ hovered }: PressState) => [style, hovered && styles.hovered]}
    >
      {line}
      <Icon name={folded ? "arrow-up01" : "arrow-down01"} size={14} tone="textFaint" />
    </Pressable>
  );
}

const styles = StyleSheet.create({
  hovered: { opacity: 0.8 },
  line: { flexDirection: "row", alignItems: "center" },
  grow: { flex: 1, minWidth: 0 },
});
