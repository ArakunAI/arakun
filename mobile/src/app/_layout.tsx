import { Stack } from "expo-router";
import { StatusBar } from "expo-status-bar";

// Before anything that reaches the computer: the encryption and the relay link.
import "../account/protocol";
import { AccountProvider, useAccount } from "../account/AccountProvider";
import { followOldAddress } from "../account/followOldAddress";
import { usePaired } from "../account/paired";
import { usePicked } from "../account/picked";
import { useComputerLink } from "../account/useComputerLink";
import { LinkContext } from "../lib/link";
import { usePush } from "../push/usePush";
import { CannotConnect, Moved } from "../screens/Arrival";
import { useCrashReports } from "../telemetry/useCrashReports";
import { useTheme } from "../theme";
import { Toaster } from "../ui";
import { useKitFonts } from "../ui/fonts";
import { useViewportFit } from "../ui/viewport";

// Before the router reads the address.
followOldAddress();

function Routes() {
  const theme = useTheme();
  const account = useAccount();
  const link = useComputerLink();
  const computer = usePicked();
  const paired = usePaired();
  usePush(link);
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
  return (
    <LinkContext.Provider value={link}>
      <StatusBar style={theme.dark ? "light" : "dark"} />
      <Stack screenOptions={{ headerShown: false, contentStyle: { backgroundColor: theme.color.background } }}>
        <Stack.Protected guard={inside} redirectTo="/signin">
          {/* What reads the link needs a computer picked; the list is where one is. */}
          <Stack.Protected guard={due} redirectTo={local ? "/pair" : "/computers"}>
            <Stack.Screen name="index" />
            <Stack.Screen name="new" />
            <Stack.Screen name="s/[session]" />
            <Stack.Screen name="usage" />
            <Stack.Screen name="settings" />
          </Stack.Protected>
          <Stack.Protected guard={!local}>
            <Stack.Screen name="computers" />
            <Stack.Screen name="all" />
          </Stack.Protected>
        </Stack.Protected>
        <Stack.Protected guard={!account.signedIn && !local}>
          <Stack.Screen name="signin" />
        </Stack.Protected>
        {/* arakun://pair?link=…, signed in or not: it says what the link is. On
            the computer's own page, the screen to pair with a code. */}
        <Stack.Screen name="pair" options={{ presentation: local ? "card" : "transparentModal" }} />
      </Stack>
      <Toaster />
    </LinkContext.Provider>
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
