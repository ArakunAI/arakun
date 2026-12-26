// The search box over a list of sessions: one computer's, or every computer's.
import { StyleSheet, TextInput, View } from "react-native";

import { textStyles, useTheme } from "../theme";
import { Icon, useFinePointer } from "../ui";

/** `bar`: in the sidebar, which has its own margins and less room. */
export function SearchField({ value, onChange, bar }: { value: string; onChange: (text: string) => void; bar?: boolean }) {
  const theme = useTheme();
  const fine = useFinePointer();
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
          borderColor: theme.color.borderSubtle,
          borderRadius: bar ? theme.radius.md : theme.radius.lg,
        },
      ]}
    >
      <Icon name="search01" tone="textFaint" />
      <TextInput
        accessibilityLabel="Search sessions"
        role="searchbox"
        placeholder="Search sessions"
        placeholderTextColor={theme.color.textFaint}
        value={value}
        onChangeText={onChange}
        autoCapitalize="none"
        autoCorrect={false}
        inputMode="search"
        returnKeyType="search"
        clearButtonMode="while-editing"
        style={[bar ? textStyles.callout : textStyles.body, styles.grow, { color: theme.color.text }]}
      />
    </View>
  );
}

const styles = StyleSheet.create({
  search: { flexDirection: "row", alignItems: "center", borderWidth: StyleSheet.hairlineWidth },
  grow: { flexGrow: 1, flexShrink: 1, minWidth: 0 },
});
