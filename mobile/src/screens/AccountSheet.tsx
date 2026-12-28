// The account button at the top right of the list, and the sheet it opens:
// who is signed in, the computers, Automations, Plan limits, Settings and Reconnect, as
// docs/design.md "Navigation on mobile" lists them and the phone page's
// AccountSheet (phone/src/components/shell/AccountSheet.tsx) has them.
import { useRouter, type Href } from "expo-router";
import { useContext, useState, type ReactElement } from "react";
import { Pressable, StyleSheet } from "react-native";

import { useAccount } from "../account/AccountProvider";
import type { AccountClient, SessionToken } from "../account/client";
import { pick, usePicked, type Computer } from "../account/picked";
import { useAccountCall, useAskSignOut } from "../account/useAccountCall";
import { LinkContext, useLink } from "../lib/link";
import { useTheme } from "../theme";
import { Glass, Group, Icon, Row, Sheet, Text, toast, useLiquidGlass, type PressState } from "../ui";
import { askComputers, seen } from "./Computers";

const askMe = (c: AccountClient, t: SessionToken) => c.me(t);

/**
 * The account's computers as the rows of a `Group`: all of them in one list
 * first when there are several, then each one, the one picked checked. For
 * what is mounted only while its sheet is open, so the account is asked only then.
 */
export function useComputerRows(close: () => void): ReactElement[] {
  const router = useRouter();
  const { signedIn } = useAccount();
  const host = useLink((s) => s.host);
  const connected = useLink((s) => s.connected);
  const computers = useAccountCall(askComputers).answer;
  const current = usePicked()?.label;

  const choose = (c: Computer) => {
    close();
    if (c.label === current) return;
    pick(c);
    router.replace("/");
  };
  const all = () => {
    close();
    router.push("/all");
  };

  if (!signedIn) return [<Row key="this" icon="computer" title={host || "This computer"} detail={connected ? "Connected" : "Not connected"} selected />];
  if (computers.k === "loading") return [<Row key="reading" icon="computer" title="Reading computers" />];
  if (computers.k !== "done") return [<Row key="failed" icon="computer" title="Your computers didn't load" detail={computers.why} />];
  const rows = computers.value.map((c) => (
    <Row key={c.label} icon={c.kind === "server" ? "server" : "computer"} title={c.name} detail={seen(c)} selected={c.label === current} onPress={() => choose(c)} />
  ));
  // Several computers: their sessions in one list too.
  if (rows.length > 1) rows.unshift(<Row key="all" icon="dashboard-square01" title="All computers" detail="Every computer's sessions in one list" chevron onPress={all} />);
  return rows;
}

/** The sheet the computer's name opens over the list: the computers, to switch to one. */
export function ComputerSwitcher({ close }: { close: () => void }) {
  return <Group>{useComputerRows(close)}</Group>;
}

/** What the sheet holds; mounted only while it is open, so its calls go only then. */
function Rows({ close }: { close: () => void }) {
  const router = useRouter();
  const link = useContext(LinkContext);
  const { signedIn } = useAccount();
  const askSignOut = useAskSignOut();
  const computers = useComputerRows(close);

  const go = (to: Href) => {
    close();
    router.push(to);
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

  return (
    <>
      <Group label="Computers">
        {computers}
        {signedIn ? <Row icon="settings01" title="Manage computers" chevron onPress={() => go("/computers")} /> : null}
      </Group>
      <Group>
        <Row icon="flash" title="Automations" detail="What your computers do on their own" chevron onPress={() => go("/automations")} />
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
        {({ pressed, hovered }: PressState) => (
          <Glass
            interactive
            fill={pressed ? theme.color.fillHover : hovered ? theme.color.fillSelected : theme.color.raised}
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
