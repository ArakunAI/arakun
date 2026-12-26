// The search box over a list of sessions: one computer's, or every computer's.
import { useRef, useState, type RefObject } from "react";
import { Platform, StyleSheet, TextInput, View, type TextInputInstance } from "react-native";

import { textStyles, useTheme } from "../theme";
import { Icon, Text, useFinePointer } from "../ui";
import { SEARCH_KEY, useSearchKey } from "./keys";

export interface SearchFieldProps {
  value: string;
  onChange: (text: string) => void;
  /** In the sidebar, which has its own margins and less room. */
  bar?: boolean;
  /** ↓ in the box: into the list under it. */
  onDown?: () => void;
  /** What it searches, where that is not sessions: "Search projects". */
  label?: string;
}

export function SearchField({ value, onChange, bar, onDown, label = "Search sessions" }: SearchFieldProps) {
  const theme = useTheme();
  const fine = useFinePointer();
  const box = useRef<TextInputInstance>(null);
  const [writing, setWriting] = useState(false);
  return (
    <View
      style={[
        styles.search,
        {
          marginHorizontal: bar ? 0 : theme.space.xl,
          marginBottom: bar ? 0 : theme.space.xs,
          paddingHorizontal: bar ? theme.space.md : theme.space.lg + theme.space.xxs,
          gap: theme.space.md,
          minHeight: bar && fine ? theme.size.toolbar : theme.size.touch,
          backgroundColor: theme.color.raised,
          borderColor: writing && Platform.OS === "web" ? theme.color.accent : theme.color.borderSubtle,
          borderRadius: bar ? theme.radius.md : theme.radius.lg,
        },
      ]}
    >
      <Icon name="search01" tone="textFaint" />
      <TextInput
        ref={box}
        accessibilityLabel={label}
        role="searchbox"
        placeholder={label}
        placeholderTextColor={theme.color.textFaint}
        value={value}
        onFocus={() => setWriting(true)}
        onBlur={() => setWriting(false)}
        onChangeText={onChange}
        onKeyPress={(e) => {
          if (e.nativeEvent.key !== "ArrowDown" || !onDown) return;
          e.preventDefault();
          onDown();
        }}
        autoCapitalize="none"
        autoCorrect={false}
        inputMode="search"
        returnKeyType="search"
        clearButtonMode="while-editing"
        style={[bar ? textStyles.callout : textStyles.body, styles.grow, { outlineWidth: 0, color: theme.color.text }]}
      />
      {/* The key goes to the sessions' box, which is the one always there. */}
      {bar && label === "Search sessions" ? <Shortcut box={box} shown={fine && !value} /> : null}
    </View>
  );
}

/** The key that comes here, while the box is empty. */
function Shortcut({ box, shown }: { box: RefObject<TextInputInstance | null>; shown: boolean }) {
  useSearchKey(box);
  return shown && SEARCH_KEY ? (
    <Text variant="caption" tone="textFaint">
      {SEARCH_KEY}
    </Text>
  ) : null;
}

const styles = StyleSheet.create({
  search: { flexDirection: "row", alignItems: "center", borderWidth: StyleSheet.hairlineWidth },
  grow: { flexGrow: 1, flexShrink: 1, minWidth: 0 },
});
