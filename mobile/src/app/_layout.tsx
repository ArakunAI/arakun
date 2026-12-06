import { Stack } from "expo-router";
import { StatusBar } from "expo-status-bar";
import { useState } from "react";

import { LinkContext } from "../lib/link";
import { demoLink } from "../screens/demo";
import { useTheme } from "../theme";
import { Toaster } from "../ui";
import { useKitFonts } from "../ui/fonts";

export default function RootLayout() {
  const theme = useTheme();
  // Until sign-in and pairing (ARAKUN-1042) give the app a computer's link,
  // every screen reads made-up sessions.
  const [link] = useState(demoLink);
  // Text drawn before Geist loads would jump when it arrives.
  const fonts = useKitFonts();
  if (!fonts) return null;
  return (
    <LinkContext.Provider value={link}>
      <StatusBar style={theme.dark ? "light" : "dark"} />
      <Stack screenOptions={{ headerShown: false, contentStyle: { backgroundColor: theme.color.background } }} />
      <Toaster />
    </LinkContext.Provider>
  );
}
