// The account's computers, to pick the one to reach, as the phone page's
// Computers screen (phone/src/routes/computers.tsx) has them.
import { useRouter } from "expo-router";
import { useEffect, useState } from "react";
import { Alert, ScrollView, StyleSheet, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { useAccount } from "../account/AccountProvider";
import { AccountError } from "../account/client";
import { agoText } from "../lib/format";
import { useTheme } from "../theme";
import { Empty, Failed, Group, Loading, Row, Text } from "../ui";

export interface Computer {
  label: string;
  name: string;
  kind?: string;
  online?: boolean;
  last_seen_at?: number;
}

/** The computer picked last, until the link to it comes (ARAKUN-1042, part 3). */
let picked: string | null = null;
export const pickedComputer = () => picked;
function remember(label: string): void {
  picked = label;
}

/** What a row says about when the computer was there. */
export function seen(c: Computer, now = Date.now() / 1000): string {
  if (c.online) return "Online";
  const when = c.last_seen_at ? agoText(c.last_seen_at, now) : "";
  if (!when) return "Offline";
  return when === "now" ? "Last seen now" : `Last seen ${when}`;
}

type Load = { k: "loading" } | { k: "list"; list: Computer[] } | { k: "blocked"; why: string } | { k: "failed"; why: string };

export function Computers() {
  const theme = useTheme();
  const router = useRouter();
  const account = useAccount();
  const { session, changed } = account;
  const [load, setLoad] = useState<Load>({ k: "loading" });

  // Each Retry is a new attempt; the effect reads the list again for it.
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    if (!session?.signedIn) return;
    // An answer that comes after the screen has gone, or after a newer attempt, is dropped.
    let live = true;
    (async () => {
      try {
        const list = (await session.call((c, t) => c.machines(t))) as Computer[];
        if (live) setLoad({ k: "list", list });
      } catch (e) {
        if (!live) return;
        if (e instanceof AccountError && e.kind === "signedOut") return changed();
        if (e instanceof AccountError && e.kind === "blocked") return setLoad({ k: "blocked", why: e.message });
        setLoad({ k: "failed", why: e instanceof Error ? e.message : String(e) });
      }
    })();
    return () => {
      live = false;
    };
  }, [session, changed, attempt]);

  const choose = (c: Computer) => {
    remember(c.label);
    router.replace("/");
  };
  const retry = () => {
    setLoad({ k: "loading" });
    setAttempt((n) => n + 1);
  };

  const signOut = () =>
    Alert.alert("Sign out of this phone?", "You can sign in again at any time.", [
      { text: "Cancel", style: "cancel" },
      {
        text: "Sign out",
        style: "destructive",
        onPress: () => {
          void session?.signOut();
          changed();
        },
      },
    ]);

  let body;
  if (load.k === "loading") body = <Loading what="Reading your computers" />;
  else if (load.k === "failed") body = <Failed title="Your computers didn't load" why={load.why} onRetry={retry} />;
  else if (load.k === "blocked") body = <Failed title="This account can't use the relay" why={load.why} />;
  else if (!load.list.length) body = <Empty title="No computers yet" hint="Sign in to Arakun on your computer. Signed in already? Turn on its Phone tab." icon="computer" />;
  else
    body = (
      <Group label="Computers">
        {load.list.map((c) => (
          <Row
            key={c.label}
            title={c.name}
            detail={`${c.kind === "server" ? "Server" : "Arakun app"} · ${seen(c)}`}
            icon={c.kind === "server" ? "server" : "computer"}
            chevron
            onPress={() => choose(c)}
          />
        ))}
      </Group>
    );

  return (
    <SafeAreaView edges={["top"]} style={styles.page}>
      <View style={{ paddingHorizontal: theme.space.xl, paddingVertical: theme.space.md }}>
        <Text variant="title" accessibilityRole="header">
          Computers
        </Text>
      </View>
      <ScrollView contentContainerStyle={{ padding: theme.space.xl, gap: theme.space.xxl, paddingBottom: theme.space.xxxl }}>
        {body}
        <Group label="This phone">
          <Row title="Sign out" danger onPress={signOut} />
        </Group>
      </ScrollView>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  page: { flex: 1 },
});
