import { Stack } from "expo-router";
import { StatusBar } from "expo-status-bar";

import { useTheme } from "../theme";
import { Toaster } from "../ui";
import { useKitFonts } from "../ui/fonts";

export default function RootLayout() {
  const theme = useTheme();
  // Text drawn before Geist loads would jump when it arrives.
  const fonts = useKitFonts();
  if (!fonts) return null;
  return (
    <>
      <StatusBar style={theme.dark ? "light" : "dark"} />
      <Stack screenOptions={{ headerShown: false, contentStyle: { backgroundColor: theme.color.background } }} />
      <Toaster />
    </>
  );
}
