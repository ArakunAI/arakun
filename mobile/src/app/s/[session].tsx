// A placeholder until the session screen (ARAKUN-1044) takes this route.
import { Stack, useLocalSearchParams } from "expo-router";
import { StyleSheet, View } from "react-native";

import { Text } from "../../ui";

export default function SessionPlaceholder() {
  const { session } = useLocalSearchParams<{ session: string }>();
  return (
    <View style={styles.page}>
      <Stack.Screen options={{ headerShown: true, title: "Session" }} />
      <Text variant="callout" tone="textSubtle">
        {session}
      </Text>
    </View>
  );
}

const styles = StyleSheet.create({
  page: { flex: 1, alignItems: "center", justifyContent: "center" },
});
