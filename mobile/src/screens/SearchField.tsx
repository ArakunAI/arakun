// The search box over a list of sessions: one computer's, or every computer's.
import { StyleSheet, TextInput, View } from "react-native";

import { textStyles, useTheme } from "../theme";
import { Icon } from "../ui";

export function SearchField({ value, onChange }: { value: string; onChange: (text: string) => void }) {
  const theme = useTheme();
  return (
    <View
      style={[
        styles.search,
        {
          marginHorizontal: theme.space.xl,
          marginBottom: theme.space.xs,
          paddingHorizontal: theme.space.lg + theme.space.xxs,
          gap: theme.space.md,
          minHeight: theme.size.touch,
          backgroundColor: theme.color.raised,
          borderColor: theme.color.borderSubtle,
          borderRadius: theme.radius.lg,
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
        style={[textStyles.body, styles.grow, { color: theme.color.text }]}
      />
    </View>
  );
}

const styles = StyleSheet.create({
  search: { flexDirection: "row", alignItems: "center", borderWidth: StyleSheet.hairlineWidth },
  grow: { flexGrow: 1, flexShrink: 1, minWidth: 0 },
});
