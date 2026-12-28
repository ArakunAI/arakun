import { DarkTheme, DefaultTheme, Stack, ThemeProvider, usePathname } from "expo-router";
import { StatusBar } from "expo-status-bar";
import * as SystemUI from "expo-system-ui";
import { useEffect, useMemo } from "react";
import { StyleSheet, useWindowDimensions, View } from "react-native";

// Before anything that reaches the computer: the encryption and the relay link.
import "../account/protocol";
import { AccountProvider, useAccount } from "../account/AccountProvider";
import { useKeepUp } from "../account/keychain";
import { usePaired } from "../account/paired";
import { usePicked } from "../account/picked";
import { useComputerLink } from "../account/useComputerLink";
import { LinkContext } from "../lib/link";
import { usePush } from "../push/usePush";
import { CannotConnect, Moved } from "../screens/Arrival";
import { paneGutter, SideContext, useWide } from "../screens/pane";
import { Sidebar } from "../screens/Sidebar";
import { TabTitle } from "../screens/TabTitle";
import { noteArrived } from "../screens/WideHome";
import { useCrashReports } from "../telemetry/useCrashReports";
import { useTheme } from "../theme";
import { Toaster, usePageMarks } from "../ui";
import { useKitFonts } from "../ui/fonts";
import { useViewportFit } from "../ui/viewport";

function Routes() {
  const theme = useTheme();
  const account = useAccount();
  const link = useComputerLink();
  const computer = usePicked();
  const paired = usePaired();
  const wide = useWide();
  const { width } = useWindowDimensions();
  const path = usePathname();
  useEffect(() => noteArrived(path), [path]);
  // A sliding screen uncovers the native root view and the navigator's own
  // background; left alone both are white, a line at the edge in dark mode.
  useEffect(() => {
    void SystemUI.setBackgroundColorAsync(theme.color.background);
  }, [theme.color.background]);
  const navigation = useMemo(() => {
    const base = theme.dark ? DarkTheme : DefaultTheme;
    const c = theme.color;
    return {
      ...base,
      colors: { ...base.colors, primary: c.accent, background: c.background, card: c.background, text: c.text, border: c.borderSubtle },
    };
  }, [theme.dark, theme.color]);
  usePageMarks();
  usePush(link);
  useKeepUp();
  useCrashReports(account.signedIn && !account.demo);
  // Nothing until the stored session is read, so a signed-in person never sees Sign in flash.
  if (!account.session || !account.way) return null;
  if (account.way === "update") return <Moved />;
  if (account.way === "unreachable") return <CannotConnect />;
  // The page served by the computer itself: no account, a pairing instead.
  const local = account.way === "local" && !account.demo;
  const inside = account.signedIn || account.demo || local;
  // A computer is picked but its link opens after this render: wait for it
  // rather than send the person to the list for a moment.
  const due = account.demo || (account.signedIn && !!computer) || (local && paired);
  if (due && !link) return null;
  // A wide window has the sidebar, and each screen in the pane at a width that reads well.
  const side = wide && due && !!link;
  const gutter = side ? paneGutter(width) : 0;
  const ground = { backgroundColor: theme.color.background };
  const stack = (
    <Stack screenOptions={{ headerShown: false, contentStyle: [ground, { paddingHorizontal: gutter }] }}>
      <Stack.Protected guard={inside} redirectTo="/signin">
        {/* What reads the link needs a computer picked; the list is where one is. */}
        <Stack.Protected guard={due} redirectTo={local ? "/pair" : "/computers"}>
          <Stack.Screen name="index" />
          <Stack.Screen name="new" />
          {/* Its header runs across the pane, so it keeps its own words narrow. */}
          <Stack.Screen name="s/[session]" options={{ contentStyle: ground }} />
          <Stack.Screen name="usage" />
          <Stack.Screen name="automations/index" />
          <Stack.Screen name="automations/[id]" />
          <Stack.Screen name="settings/index" />
        </Stack.Protected>
        <Stack.Protected guard={!local}>
          <Stack.Screen name="computers/index" />
          <Stack.Screen name="computers/[label]/index" />
          <Stack.Screen name="computers/[label]/checkpoints" />
          <Stack.Screen name="computers/[label]/network" />
          <Stack.Screen name="all" />
          <Stack.Screen name="settings/keychain" />
          <Stack.Screen name="settings/secret" />
        </Stack.Protected>
      </Stack.Protected>
      <Stack.Protected guard={!account.signedIn && !local}>
        <Stack.Screen name="signin" />
      </Stack.Protected>
      {/* arakun://pair?link=…, signed in or not: it says what the link is. On
          the computer's own page, the screen to pair with a code. */}
      <Stack.Screen name="pair" options={{ presentation: local ? "card" : "transparentModal" }} />
    </Stack>
  );
  return (
    <ThemeProvider value={navigation}>
      <LinkContext.Provider value={link}>
        {due ? <TabTitle /> : null}
        <StatusBar style={theme.dark ? "light" : "dark"} />
        {/* One tree at every width, so a window that crosses WIDE keeps its screens. */}
        <View style={[styles.frame, { backgroundColor: theme.color.background }]}>
          <SideContext.Provider value={side}>
            {side ? <Sidebar /> : null}
            <View style={styles.pane}>{stack}</View>
          </SideContext.Provider>
        </View>
        <Toaster />
      </LinkContext.Provider>
    </ThemeProvider>
  );
}

export default function RootLayout() {
  // On the page, the height the keyboard leaves, on every screen.
  useViewportFit();
  // Text drawn before Geist loads would jump when it arrives.
  const fonts = useKitFonts();
  if (!fonts) return null;
  return (
    <AccountProvider>
      <Routes />
    </AccountProvider>
  );
}

const styles = StyleSheet.create({
  frame: { flex: 1, flexDirection: "row" },
  pane: { flex: 1, minWidth: 0 },
});
