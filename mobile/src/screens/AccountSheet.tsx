// The account button at the top right of the list, and the sheet it opens:
// who is signed in, the computers, Plan limits, Settings and Reconnect, as
// docs/design.md "Navigation on mobile" lists them and the phone page's
// AccountSheet (phone/src/components/shell/AccountSheet.tsx) has them.
import { useRouter, type Href } from "expo-router";
import { useContext, useState } from "react";
import { Pressable, StyleSheet } from "react-native";

import { useAccount } from "../account/AccountProvider";
import type { AccountClient, SessionToken } from "../account/client";
import { pick, usePicked, type Computer } from "../account/picked";
import { useAccountCall, useAskSignOut } from "../account/useAccountCall";
import { LinkContext, useLink } from "../lib/link";
import { useTheme } from "../theme";
import { Glass, Group, Icon, Row, Sheet, Text, toast, useLiquidGlass } from "../ui";
import { askComputers, seen } from "./Computers";

const askMe = (c: AccountClient, t: SessionToken) => c.me(t);

/** What the sheet holds; mounted only while it is open, so its calls go only then. */
function Rows({ close }: { close: () => void }) {
  const router = useRouter();
  const link = useContext(LinkContext);
  const { signedIn } = useAccount();
  const host = useLink((s) => s.host);
  const connected = useLink((s) => s.connected);
  const computers = useAccountCall(askComputers).answer;
  const askSignOut = useAskSignOut();
  const current = usePicked()?.label;

  const go = (to: Href) => {
    close();
    router.push(to);
  };
  const choose = (c: Computer) => {
    close();
    if (c.label === current) return;
    pick(c);
    router.replace("/");
  };
  const reconnect = () => {
    close();
    link?.retryNow();
    toast("Reconnecting");
  };
  const signOut = () => {
    close();
    askSignOut();
  };

  let list;
  if (!signedIn) list = <Row icon="computer" title={host || "This computer"} detail={connected ? "Connected" : "Not connected"} selected />;
  else if (computers.k === "loading") list = <Row icon="computer" title="Reading computers" />;
  else if (computers.k !== "done") list = <Row icon="computer" title="Your computers didn't load" detail={computers.why} />;
  else
    list = computers.value.map((c) => (
      <Row key={c.label} icon={c.kind === "server" ? "server" : "computer"} title={c.name} detail={seen(c)} selected={c.label === current} onPress={() => choose(c)} />
    ));

  return (
    <>
      <Group label="Computers">
        {/* Several computers: their sessions in one list too. */}
        {signedIn && computers.k === "done" && computers.value.length > 1 ? (
          <Row icon="dashboard-square01" title="All computers" detail="Every computer's sessions in one list" chevron onPress={() => go("/all")} />
        ) : null}
        {list}
        {signedIn ? <Row icon="settings01" title="Manage computers" chevron onPress={() => go("/computers")} /> : null}
      </Group>
      <Group>
        <Row icon="gauge" title="Plan limits" detail="How much of each agent's plan is used" chevron onPress={() => go("/usage")} />
        <Row icon="settings01" title="Settings" chevron onPress={() => go("/settings")} />
        <Row icon="refresh01" title="Reconnect" onPress={reconnect} />
        {signedIn ? <Row title="Sign out" danger onPress={signOut} /> : null}
      </Group>
    </>
  );
}

/** The round button at the top right: the account's initial, or a person when there is no account. */
export function AccountButton() {
  const theme = useTheme();
  const { signedIn } = useAccount();
  const [open, setOpen] = useState(false);
  const me = useAccountCall(askMe).answer;
  const login = signedIn && me.k === "done" ? me.value.login : "";
  const size = theme.size.touch;
  const glass = useLiquidGlass();
  return (
    <>
      <Pressable
        accessibilityRole="button"
        accessibilityLabel="Account"
        accessibilityState={{ expanded: open }}
        onPress={() => setOpen(true)}
        style={{ width: size, height: size }}
      >
        {({ pressed }) => (
          <Glass
            interactive
            fill={pressed ? theme.color.fillHover : theme.color.raised}
            style={[styles.button, { borderRadius: size / 2, borderColor: glass ? "transparent" : theme.color.borderSubtle }]}
          >
            {login ? <Text variant="bodyStrong">{login[0].toUpperCase()}</Text> : <Icon name="user" tone="textMuted" />}
          </Glass>
        )}
      </Pressable>
      <Sheet open={open} title={login || "Account"} onClose={() => setOpen(false)}>
        {open ? <Rows close={() => setOpen(false)} /> : null}
      </Sheet>
    </>
  );
}

const styles = StyleSheet.create({
  button: { flex: 1, alignItems: "center", justifyContent: "center", overflow: "hidden", borderWidth: StyleSheet.hairlineWidth },
});
