import { Stack } from "expo-router";
import { StatusBar } from "expo-status-bar";

import { useTheme } from "../theme";

export default function RootLayout() {
  const theme = useTheme();
  return (
    <>
      <StatusBar style={theme.dark ? "light" : "dark"} />
      <Stack screenOptions={{ headerShown: false, contentStyle: { backgroundColor: theme.color.background } }} />
    </>
  );
}
