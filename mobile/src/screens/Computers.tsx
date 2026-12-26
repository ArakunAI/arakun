// The account's computers, to pick the one to reach, as the phone page's
// Computers screen (phone/src/routes/computers.tsx) has them.
import { useRouter } from "expo-router";
import { useCallback, useEffect, useState } from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { useAccount } from "../account/AccountProvider";
import { AccountError, type AccountClient, type SessionToken } from "../account/client";
import { usePhoneKeychain } from "../account/keychain";
import { pick, pickedComputer, type Computer } from "../account/picked";
import { useAccountCall, useAskSignOut } from "../account/useAccountCall";
import { cloudRemoveQuestion } from "../lib/cloud";
import { agoText } from "../lib/format";
import { useTheme } from "../theme";
import { ask, Button, Empty, Failed, Group, Loading, Row, Text, toast } from "../ui";
import { CloudGroup, useCloud, useCloudFlag, useOnCloudChange } from "./CloudGroup";

/** What a row says about when the computer was there. */
export function seen(c: Pick<Computer, "online" | "last_seen_at">, now = Date.now() / 1000): string {
  if (c.online) return "Online";
  const when = c.last_seen_at ? agoText(c.last_seen_at, now) : "";
  if (!when) return "Offline";
  return when === "now" ? "Last seen now" : `Last seen ${when}`;
}

/** The account's computers, as `/machines` lists them. */
export const askComputers = (c: AccountClient, t: SessionToken) => c.machines(t) as Promise<Computer[]>;

export function Computers() {
  const theme = useTheme();
  const router = useRouter();
  const { session, changed } = useAccount();
  const { answer: load, retry, refresh } = useAccountCall(askComputers);
  const signOut = useAskSignOut();
  const cloud = useCloud(useCloudFlag());
  const keychain = usePhoneKeychain();
  // One removed or made on its own screen leaves or joins this list too.
  useOnCloudChange(refresh);
  const clouds = new Set((cloud.machines ?? []).map((m) => m.label));
  // Editing, each row has Remove in place of opening the computer: a row
  // that opens cannot hold a button of its own.
  const [editing, setEditing] = useState(false);

  const choose = useCallback(
    (c: Computer) => {
      pick(c);
      router.replace("/");
    },
    [router],
  );
  // With one computer and none picked there is nothing to choose: it opens.
  const only = load.k === "done" && load.value.length === 1 ? load.value[0] : null;
  useEffect(() => {
    if (only && !pickedComputer()) choose(only);
  }, [only, choose]);

  const remove = (c: Computer) => {
    // Off the account alone, a cloud environment's container would stay and
    // come back to the list at its next start: it is deleted instead.
    if (clouds.has(c.label)) {
      ask(cloudRemoveQuestion(c.name), undefined, [
        { text: "Cancel", style: "cancel" },
        {
          text: "Remove",
          style: "destructive",
          onPress: async () => {
            if (!(await cloud.act((client, t) => client.cloudAction(t, c.label, "remove")))) return;
            void keychain?.environment(c.label, false);
            if (pickedComputer()?.label === c.label) pick(null);
          },
        },
      ]);
      return;
    }
    ask(`Remove ${c.name} from your account?`, "If it is still signed in, it comes back the next time it connects.", [
      { text: "Cancel", style: "cancel" },
      {
        text: "Remove",
        style: "destructive",
        onPress: async () => {
          try {
            await session?.call((client, t) => client.removeMachine(t, c.label));
          } catch (e) {
            if (e instanceof AccountError && e.kind === "signedOut") return changed();
            return toast(`Could not remove ${c.name}`);
          }
          if (pickedComputer()?.label === c.label) pick(null);
          retry();
        },
      },
    ]);
  };

  let body;
  if (load.k === "loading") body = <Loading what="Reading your computers" />;
  else if (load.k === "failed") body = <Failed title="Your computers didn't load" why={load.why} onRetry={retry} />;
  else if (load.k === "blocked") body = <Failed title="This account can't use the relay" why={load.why} />;
  else if (!load.value.length) body = <Empty title="No computers yet" hint="Sign in to Arakun on your computer. Signed in already? Turn on its Phone tab." icon="computer" />;
  else
    body = (
      <Group label="Computers">
        {load.value.length > 1 && !editing ? (
          <Row icon="dashboard-square01" title="All computers" detail="Every computer's sessions in one list" chevron onPress={() => router.push("/all")} />
        ) : null}
        {load.value.map((c) => (
          <Row
            key={c.label}
            title={c.name}
            detail={`${clouds.has(c.label) ? "Cloud environment" : c.kind === "server" ? "Server" : "Arakun app"} · ${seen(c)}`}
            icon={clouds.has(c.label) ? "server-stack01" : c.kind === "server" ? "server" : "computer"}
            {...(editing
              ? { trailing: <Button label="Remove" accessibilityLabel={`Remove ${c.name}`} kind="ghost" small onPress={() => remove(c)} /> }
              : { chevron: true, onPress: () => choose(c) })}
          />
        ))}
      </Group>
    );

  return (
    <SafeAreaView edges={["top"]} style={styles.page}>
      <View style={[styles.head, { gap: theme.space.md, paddingHorizontal: theme.space.xl, paddingVertical: theme.space.md }]}>
        <Text variant="title" accessibilityRole="header" style={styles.grow}>
          Computers
        </Text>
        {load.k === "done" && load.value.length ? (
          <Button label={editing ? "Done" : "Edit"} accessibilityLabel={editing ? "Done editing computers" : "Edit computers"} kind="ghost" small onPress={() => setEditing(!editing)} />
        ) : null}
      </View>
      <ScrollView contentContainerStyle={{ padding: theme.space.xl, gap: theme.space.xxl, paddingBottom: theme.space.xxxl }}>
        {body}
        {load.k === "done" ? <CloudGroup cloud={cloud} /> : null}
        <Group label="This phone">
          <Row title="Sign out" danger onPress={signOut} />
        </Group>
      </ScrollView>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  page: { flex: 1 },
  head: { flexDirection: "row", alignItems: "center" },
  grow: { flex: 1, minWidth: 0 },
});
