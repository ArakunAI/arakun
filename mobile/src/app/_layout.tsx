import { Stack } from "expo-router";
import { StatusBar } from "expo-status-bar";
import { useState } from "react";
import { Platform } from "react-native";

import { AccountProvider, useAccount } from "../account/AccountProvider";
import { LinkContext } from "../lib/link";
import { demoLink } from "../screens/demo";
import { useTheme } from "../theme";
import { Toaster } from "../ui";
import { useKitFonts } from "../ui/fonts";

function Routes() {
  const theme = useTheme();
  const account = useAccount();
  // Until the link to a computer comes (ARAKUN-1042, part 3), every screen
  // reads made-up sessions, signed in or not.
  const [link] = useState(demoLink);
  // The page signs in through its own host, with its cookie: the web build
  // stays open until it takes the page's place (ARAKUN-1047).
  const native = Platform.OS !== "web";
  // Nothing until the stored session is read, so a signed-in person never sees Sign in flash.
  if (native && !account.session) return null;
  const inside = !native || account.signedIn || account.demo;
  return (
    <LinkContext.Provider value={link}>
      <StatusBar style={theme.dark ? "light" : "dark"} />
      <Stack screenOptions={{ headerShown: false, contentStyle: { backgroundColor: theme.color.background } }}>
        <Stack.Protected guard={inside} redirectTo="/signin">
          <Stack.Screen name="index" />
          <Stack.Screen name="new" />
          <Stack.Screen name="s/[session]" />
          <Stack.Screen name="computers" />
        </Stack.Protected>
        <Stack.Protected guard={native && !account.signedIn}>
          <Stack.Screen name="signin" />
        </Stack.Protected>
      </Stack>
      <Toaster />
    </LinkContext.Provider>
  );
}

export default function RootLayout() {
  // Text drawn before Geist loads would jump when it arrives.
  const fonts = useKitFonts();
  if (!fonts) return null;
  return (
    <AccountProvider>
      <Routes />
    </AccountProvider>
  );
}
