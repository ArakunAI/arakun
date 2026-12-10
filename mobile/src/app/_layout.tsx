import { Stack } from "expo-router";
import { StatusBar } from "expo-status-bar";

// Before anything that reaches the computer: the encryption and the relay link.
import "../account/protocol";
import { AccountProvider, useAccount } from "../account/AccountProvider";
import { usePicked } from "../account/picked";
import { useComputerLink } from "../account/useComputerLink";
import { LinkContext } from "../lib/link";
import { usePush } from "../push/usePush";
import { useCrashReports } from "../telemetry/useCrashReports";
import { useTheme } from "../theme";
import { Toaster } from "../ui";
import { useKitFonts } from "../ui/fonts";

function Routes() {
  const theme = useTheme();
  const account = useAccount();
  const link = useComputerLink();
  const computer = usePicked();
  usePush(link);
  useCrashReports(account.signedIn && !account.demo);
  // Nothing until the stored session is read, so a signed-in person never sees Sign in flash.
  if (!account.session) return null;
  const inside = account.signedIn || account.demo;
  // A computer is picked but its link opens after this render: wait for it
  // rather than send the person to the list for a moment.
  const due = account.demo || (account.signedIn && !!computer);
  if (due && !link) return null;
  return (
    <LinkContext.Provider value={link}>
      <StatusBar style={theme.dark ? "light" : "dark"} />
      <Stack screenOptions={{ headerShown: false, contentStyle: { backgroundColor: theme.color.background } }}>
        <Stack.Protected guard={inside} redirectTo="/signin">
          {/* What reads the link needs a computer picked; the list is where one is. */}
          <Stack.Protected guard={due} redirectTo="/computers">
            <Stack.Screen name="index" />
            <Stack.Screen name="new" />
            <Stack.Screen name="s/[session]" />
            <Stack.Screen name="usage" />
            <Stack.Screen name="settings" />
          </Stack.Protected>
          <Stack.Screen name="computers" />
          <Stack.Screen name="all" />
        </Stack.Protected>
        <Stack.Protected guard={!account.signedIn}>
          <Stack.Screen name="signin" />
        </Stack.Protected>
        {/* arakun://pair?link=…, signed in or not: it says what the link is. */}
        <Stack.Screen name="pair" options={{ presentation: "transparentModal" }} />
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
