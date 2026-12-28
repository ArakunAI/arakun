// Settings on the native app: the computer reached, which notices it sends
// this phone, the account's signed-in devices, and this phone, as the phone
// page's Settings screen (phone/src/routes/settings.tsx) has them on the
// account host.
import { useRouter } from "expo-router";
import { useCallback, useContext, useEffect, useState } from "react";
import { Alert, Linking, Platform, ScrollView, StyleSheet } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { useAccount } from "../account/AccountProvider";
import { AccountError, type AccountClient, type SessionToken } from "../account/client";
import { useAccountCall, useAskSignOut } from "../account/useAccountCall";
import { device } from "../account/useSignIn";
import { agoText, clock } from "../lib/format";
import { liveAllowed, setLiveWanted, useLiveWanted } from "../live/start";
import { followAccount, permission, turnOff, turnOn, wanted } from "../push/register";
import { setCrashReports, useCrashConsent } from "../telemetry/crashReports";
import { HERE } from "../lib/here";
import { LinkContext, useLink } from "../lib/link";
import { useTheme } from "../theme";
import { ask, Button, Group, Row, Text, Toggle, toast } from "../ui";
import { BrowserNotices, Unpair } from "./BrowserSettings";
import { askComputers } from "./Computers";
import { PageHead } from "./PageHead";

export type Notices = { done: boolean; input: boolean; error: boolean; away_after_secs: number; min_turn_secs: number };
/** What the computer does for a field it did not send: an older one knows no numbers. */
export const NOTICE_DEFAULTS: Notices = { done: true, input: true, error: true, away_after_secs: 120, min_turn_secs: 30 };
const AWAY: [number, string][] = [[0, "Always"], [60, "1 min"], [120, "2 min"], [300, "5 min"], [900, "15 min"]];
const SHORTEST: [number, string][] = [[0, "Off"], [15, "15 s"], [30, "30 s"], [60, "1 min"], [300, "5 min"]];

/** A device signed in to the account, as `/sessions` lists it. */
export interface SignedInDevice {
  id: string;
  name: string;
  kind?: string;
  last_used_at?: number;
  current?: boolean;
}

/** What a device is, by the `kind` it signed in with. */
export function kindName(kind?: string): string {
  return ({ app: "Arakun app", server: "Server", phone: "Phone page", ios: "iPhone app", android: "Android app" } as Record<string, string>)[kind ?? ""] ?? "Device";
}

/** The line under a signed-in device: what it is and when it was used. */
export function deviceLine(d: SignedInDevice, now?: number): string {
  const used = d.last_used_at ? agoText(d.last_used_at, now) : "";
  return [kindName(d.kind), used ? `used ${used}` : ""].filter(Boolean).join(" · ");
}

const askMe = (c: AccountClient, t: SessionToken) => c.me(t);
const askDevices = (c: AccountClient, t: SessionToken) => c.sessions(t) as Promise<SignedInDevice[]>;

/** One number out of a few, as a list with the one picked checked. */
function Choice({ title, value, choices, onPick }: { title: string; value: number; choices: [number, string][]; onPick: (n: number) => void }) {
  return (
    <Group label={title}>
      {choices.map(([n, label]) => (
        <Row key={n} title={label} selected={n === value} onPress={() => onPick(n)} />
      ))}
    </Group>
  );
}

/**
 * Whether this phone gets notices at all. On only while the person wants them,
 * the system allows them and the computer holds this phone's subscription.
 */
function PhoneNotices({ notifying }: { notifying: boolean }) {
  const link = useContext(LinkContext);
  const { session, demo } = useAccount();
  const [state, setState] = useState<{ want: boolean; denied: boolean } | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let live = true;
    void Promise.all([wanted(), permission()]).then(([want, p]) => live && setState({ want, denied: p === "denied" }));
    return () => {
      live = false;
    };
  }, [notifying]);

  if (!state || !link || demo || !session?.signedIn) return null;
  const on = state.want && !state.denied && notifying;

  const set = async (next: boolean) => {
    setBusy(true);
    try {
      if (!next) {
        if (!(await turnOff(link))) toast("Could not tell the computer. Try again.");
        setState({ want: false, denied: state.denied });
        return;
      }
      const r = await turnOn(link, session.client.base);
      if (r === "denied") {
        setState({ want: false, denied: true });
        Alert.alert("Notifications are off for Arakun", "Turn them on in this phone's settings, then try again.", [
          { text: "Cancel", style: "cancel" },
          { text: "Open settings", onPress: () => void Linking.openSettings() },
        ]);
      } else if (r === "unavailable") {
        toast("Notifications aren't available in this build of Arakun.");
      } else if (r === "unsent") {
        setState({ want: true, denied: false });
        toast("Could not tell the computer. Try again.");
      } else {
        setState({ want: true, denied: false });
      }
    } finally {
      void followAccount(session);
      setBusy(false);
    }
  };

  return (
    <Toggle
      icon="notification01"
      title="Notifications on this phone"
      detail={state.denied ? "Off in this phone's settings." : "When an agent finishes, needs you, or stops on an error."}
      on={on}
      disabled={busy}
      onChange={(next) => void set(next)}
    />
  );
}

/** Whether working sessions show in a Live Activity. The system has a switch of its own, which wins. */
function LiveActivitySwitch() {
  const want = useLiveWanted();
  const { demo } = useAccount();
  const allowed = liveAllowed();
  if (want === undefined || allowed === null || demo) return null;
  const set = (on: boolean) => {
    if (on && !allowed) {
      Alert.alert("Live Activities are off for Arakun", "Turn them on in this phone's settings, then try again.", [
        { text: "Cancel", style: "cancel" },
        { text: "Open settings", onPress: () => void Linking.openSettings() },
      ]);
    }
    void setLiveWanted(on);
  };
  return (
    <Toggle
      icon="activity01"
      title="Live Activity"
      detail={allowed ? "Working sessions on the Lock Screen and in the Dynamic Island." : "Off in this phone's settings."}
      on={want && allowed}
      onChange={set}
    />
  );
}

/** Which notices the computer sends this phone; the computer keeps the choice. */
function NoticeSettings({ computers }: { computers: number }) {
  const link = useContext(LinkContext);
  const me = useLink((s) => s.me);
  const host = useLink((s) => s.host);
  // What the person just picked, until the computer's own answer replaces it.
  const [picked, setPicked] = useState<Notices | null>(null);
  const notices: Notices = picked ?? { ...NOTICE_DEFAULTS, ...(me?.notices || {}) };
  if (!me) return null;

  // The one changed is sent with the three switches: a computer from before
  // the away time and the shortest turn reads all three or answers 400.
  const set = async (patch: Partial<Notices>) => {
    const before = notices;
    const next = { ...before, ...patch };
    setPicked(next);
    try {
      const res = await link!.fetch("/push", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ notices: { done: next.done, input: next.input, error: next.error, ...patch } }),
      });
      if (!res.ok) throw new Error(String(res.status));
      setPicked({ ...next, ...((await res.json()).notices || {}) });
    } catch {
      setPicked(before);
      toast("Could not save that");
    }
  };

  return (
    <>
      <Group label="Notifications">
        {Platform.OS !== "web" ? <PhoneNotices notifying={!!me.notifying} /> : <BrowserNotices />}
        {me.live === undefined ? null : <LiveActivitySwitch />}
        {computers > 1 && host ? <Row icon="computer" title="From one computer" detail={`Notifications come only from the computer opened last, ${host}.`} /> : null}
        <Toggle icon="tick02" title="Turn finished" detail="When an agent is done and waits for you." on={notices.done} onChange={(on) => set({ done: on })} />
        <Toggle icon="help-circle" title="Needs permission or answer" detail="When an agent asks to run a tool or asks you a question." on={notices.input} onChange={(on) => set({ input: on })} />
        <Toggle icon="alert-circle" title="Something went wrong" detail="When a turn stops on an error or an automation fails." on={notices.error} onChange={(on) => set({ error: on })} />
      </Group>
      <Choice title="Only when I'm away for" value={notices.away_after_secs} choices={AWAY} onPick={(n) => set({ away_after_secs: n })} />
      <Choice title="Turns shorter than this stay quiet" value={notices.min_turn_secs} choices={SHORTEST} onPick={(n) => set({ min_turn_secs: n })} />
    </>
  );
}

/** The account's signed-in devices, this phone marked, each other one with Sign out. */
function SignedInDevices() {
  const { session, changed } = useAccount();
  const { answer, retry } = useAccountCall(askDevices);
  const signOut = useCallback(
    (d: SignedInDevice) =>
      ask(`Sign out ${d.name}?`, "It needs to sign in again to reach your computers.", [
        { text: "Cancel", style: "cancel" },
        {
          text: "Sign out",
          style: "destructive",
          onPress: async () => {
            try {
              await session?.call((c, t) => c.signOutSession(t, d.id));
            } catch (e) {
              if (e instanceof AccountError && e.kind === "signedOut") return changed();
              toast(`Could not sign out ${d.name}`);
            }
            retry();
          },
        },
      ]),
    [session, changed, retry],
  );
  let rows;
  if (answer.k === "loading") rows = <Row title="Asking your account…" />;
  else if (answer.k !== "done") rows = <Row title="Could not ask your account." detail={answer.why} />;
  else
    rows = answer.value.map((d) => (
      <Row
        key={d.id}
        title={d.name}
        detail={deviceLine(d)}
        trailing={
          d.current ? (
            <Text variant="caption" tone="textSubtle">
              This phone
            </Text>
          ) : /^[0-9a-f]{32}$/.test(String(d.id)) ? (
            <Button label="Sign out" accessibilityLabel={`Sign out ${d.name}`} kind="ghost" small onPress={() => signOut(d)} />
          ) : null
        }
      />
    ));
  return <Group label="Signed-in devices">{rows}</Group>;
}

/** How the page served by the computer itself reaches it, from its address. */
function onItsOwnServer(): string {
  if (/\.ts\.net$/.test(location.hostname)) return "Connected through Tailscale";
  if (location.protocol === "https:") return "Connected over HTTPS";
  return "Connected on the local network";
}

export function Settings() {
  const theme = useTheme();
  const router = useRouter();
  const crashReports = useCrashConsent();
  const { signedIn, demo, way } = useAccount();
  const host = useLink((s) => s.host);
  const connected = useLink((s) => s.connected);
  const pcOffline = useLink((s) => s.pcOffline);
  const me = useAccountCall(askMe).answer;
  const computers = useAccountCall(askComputers).answer;
  const askSignOut = useAskSignOut();
  const login = me.k === "done" ? me.value.login : "";

  return (
    <SafeAreaView edges={["top"]} style={styles.page}>
      <PageHead title="Settings" place />
      <ScrollView contentContainerStyle={{ padding: theme.space.xl, gap: theme.space.xxl, paddingBottom: theme.space.xxxl }}>
        <Group label="Computer">
          <Row
            icon="computer"
            title={host || "Not connected"}
            detail={
              demo
                ? `Sample sessions ${HERE}, with no computer behind them`
                : connected
                  ? way === "local"
                    ? onItsOwnServer()
                    : "Connected through the relay, end-to-end encrypted"
                  : pcOffline
                    ? `Away since ${clock(pcOffline)}`
                    : "Reconnecting…"
            }
          />
        </Group>
        <NoticeSettings computers={computers.k === "done" ? computers.value.length : 0} />
        {signedIn ? (
          <Group>
            <Row icon="square-lock02" title="Keychain" detail="Secrets your agents can use" chevron onPress={() => router.push("/settings/keychain")} />
          </Group>
        ) : null}
        {signedIn ? <SignedInDevices /> : null}
        <Group label={Platform.OS === "web" ? "This browser" : "This phone"}>
          <Row icon="user" title={device().name || "This phone"} detail={login ? `Signed in as ${login}` : ""} />
          {Platform.OS !== "web" ? (
            <Toggle
              icon="alert-circle"
              title="Send crash reports"
              detail="Where in its code Arakun crashed. Never your sessions, messages or code."
              on={crashReports === true}
              onChange={(on) => void setCrashReports(on)}
            />
          ) : null}
          {signedIn ? (
            <Row
              title="Sign out"
              detail={`This ${Platform.OS === "web" ? "browser" : "phone"} will need to sign in again to reach your computers.`}
              danger
              onPress={askSignOut}
            />
          ) : null}
          {way === "local" ? <Unpair /> : null}
        </Group>
      </ScrollView>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  page: { flex: 1 },
});
