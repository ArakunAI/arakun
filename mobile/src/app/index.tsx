import { StyleSheet, Text, View } from "react-native";

import { useTheme } from "../theme";

// A placeholder until the session list (ARAKUN-1043) takes this route.
export default function Home() {
  const theme = useTheme();
  return (
    <View style={styles.page}>
      <Text accessibilityRole="header" style={[theme.type.title, { color: theme.color.text }]}>
        Arakun
      </Text>
    </View>
  );
}

const styles = StyleSheet.create({
  page: { flex: 1, alignItems: "center", justifyContent: "center" },
});
