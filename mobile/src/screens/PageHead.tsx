// The top of a page reached from the list: Back, the title, and what acts on the page.
import { useRouter } from "expo-router";
import type { ReactNode } from "react";
import { StyleSheet, View } from "react-native";

import { useTheme } from "../theme";
import { IconButton, Text } from "../ui";
import { useSide } from "./pane";

/** `place`: the sidebar leads to it, so with a sidebar there is nothing to go back to. */
export function PageHead({ title, place, children }: { title: string; place?: boolean; children?: ReactNode }) {
  const theme = useTheme();
  const router = useRouter();
  const side = useSide();
  // Opened from a link with nothing under it, Back goes to the list.
  const back = () => (router.canGoBack() ? router.back() : router.replace("/"));
  return (
    <View style={[styles.head, { gap: theme.space.md, paddingHorizontal: theme.space.xl, paddingVertical: theme.space.md }]}>
      {place && side ? null : <IconButton icon="arrow-left01" label="Back" onPress={back} />}
      <Text variant="title" accessibilityRole="header" numberOfLines={1} style={styles.grow}>
        {title}
      </Text>
      {children}
    </View>
  );
}

const styles = StyleSheet.create({
  head: { flexDirection: "row", alignItems: "center" },
  grow: { flex: 1, minWidth: 0 },
});
