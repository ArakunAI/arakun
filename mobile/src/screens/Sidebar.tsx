// The column on the left of a wide window (WIDE and up): the computer, the
// three places, New session and the sessions that are live, with the screen
// in the pane next to it. A phone, and a window narrower than WIDE, have the
// list as the first screen instead. ARAKUN-1286 has the design.
import { usePathname, useRouter } from "expo-router";
import { useContext, useEffect } from "react";
import { Pressable, ScrollView, StyleSheet, useWindowDimensions, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { useAccount } from "../account/AccountProvider";
import type { AccountClient, SessionToken } from "../account/client";
import { useAccountCall, useAskSignOut } from "../account/useAccountCall";
import { LinkContext, useLink } from "../lib/link";
import type { InboxSession } from "../lib/model";
import { openSession } from "../lib/start";
import { inboxGroups, needsYou } from "../lib/sessions";
import { tokens, useTheme } from "../theme";
import { Button, Empty, Icon, Loading, StatusMark, Text, type IconName, type SessionState } from "../ui";
import { rowLine } from "./SessionList";

/** The narrowest window with a sidebar: a laptop, or a tablet held sideways. */
export const WIDE = 1200;
/** The sidebar's width, as the phone page's. */
export const SIDEBAR_WIDTH = 288;
/** How wide a screen in the pane grows: lines longer than this are hard to read. */
export const READABLE_WIDTH = 880;

const STATE: Record<NonNullable<InboxSession["status"]>, SessionState> = {
  working: "working",
  needs_input: "needsYou",
  error: "failed",
  idle: "done",
};

const PLACES: { to: "/" | "/usage" | "/settings"; label: string; icon: IconName }[] = [
  { to: "/", label: "Sessions", icon: "message-multiple01" },
  { to: "/usage", label: "Plan limits", icon: "gauge" },
  { to: "/settings", label: "Settings", icon: "settings01" },
];

const askMe = (c: AccountClient, t: SessionToken) => c.me(t);

/** Whether the window is wide enough for the sidebar. */
export function useWide(): boolean {
  return useWindowDimensions().width >= WIDE;
}

/** The space on each side of a screen in the pane, so it is READABLE_WIDTH at most. */
export function usePaneGutter(): number {
  const { width } = useWindowDimensions();
  return Math.max(0, Math.floor((width - SIDEBAR_WIDTH - READABLE_WIDTH) / 2));
}

// Whether the pane has shown anything but Sessions yet. On the way in it opens
// what needs you; after that, Sessions shows the list, or it would land on
// that session again and the list would never show.
let arrived = false;

// The screens on the way in, before a computer's sessions show.
const ON_THE_WAY = ["/", "/signin", "/pair", "/computers", "/all"];

export function noteArrived(path: string): void {
  if (!ON_THE_WAY.includes(path)) arrived = true;
}

export function hasArrived(): boolean {
  return arrived;
}

/**
 * The pane on the way in, with no session open: the first that needs you,
 * else what the list would say, the sidebar being the list here.
 */
export function WideHome() {
  const router = useRouter();
  const link = useContext(LinkContext);
  const first = useLink((s) => s.inbox.find(needsYou)?.id);
  const any = useLink((s) => s.inbox.length > 0);
  const connected = useLink((s) => s.connected);
  useEffect(() => {
    if (!first) return;
    if (link) openSession(link, first);
    router.replace({ pathname: "/s/[session]", params: { session: first } });
  }, [first, link, router]);
  if (any) return <Empty title="Pick a session on the left." />;
  if (connected) return <Empty title="No sessions yet" hint="Start one with New session, or on the computer." />;
  return <Loading what="Reaching the computer" />;
}

/** One line of the sidebar: lit while it is, or holds, the screen in the pane; a press on the screen already there does nothing. */
function Item({ label, on, here = on, onPress, children }: { label: string; on: boolean; here?: boolean; onPress: () => void; children: React.ReactNode }) {
  const theme = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      accessibilityState={{ selected: on }}
      onPress={here ? undefined : onPress}
      style={({ pressed, hovered }: { pressed: boolean; hovered?: boolean }) => [
        styles.item,
        {
          gap: theme.space.md,
          minHeight: theme.size.touch,
          paddingHorizontal: theme.space.md,
          paddingVertical: theme.space.sm,
          borderRadius: theme.radius.md,
          backgroundColor: on ? theme.color.fillSelected : pressed || hovered ? theme.color.fillHover : undefined,
        },
      ]}
    >
      {children}
    </Pressable>
  );
}

/** The computer the pane reaches, and whether it is there. */
function Computer() {
  const theme = useTheme();
  const router = useRouter();
  const { signedIn } = useAccount();
  const host = useLink((s) => s.host);
  const connected = useLink((s) => s.connected);
  const pcOffline = useLink((s) => s.pcOffline);
  const state = connected ? "Online" : pcOffline ? "Away" : "Reconnecting…";
  const body = (
    <>
      <Icon name="computer" size={20} tone="textMuted" />
      <View style={styles.grow}>
        <Text variant="bodyStrong" numberOfLines={1}>
          {host || "This computer"}
        </Text>
        <Text variant="caption" tone="textSubtle">
          {state}
        </Text>
      </View>
      {connected ? <View style={[styles.dot, { backgroundColor: theme.color.success, borderRadius: theme.radius.sm }]} /> : null}
    </>
  );
  const card = { borderWidth: StyleSheet.hairlineWidth, borderColor: theme.color.borderSubtle, borderRadius: theme.radius.lg, backgroundColor: theme.color.raised };
  // With an account, the other computers are a tap away.
  if (!signedIn) return <View style={[styles.item, card, { gap: theme.space.md, padding: theme.space.md }]}>{body}</View>;
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={`${host || "This computer"}, ${state}. Computers`}
      onPress={() => router.navigate("/computers")}
      style={[styles.item, card, { gap: theme.space.md, padding: theme.space.md }]}
    >
      {body}
    </Pressable>
  );
}

function Session({ s, on, onOpen }: { s: InboxSession; on: boolean; onOpen: (id: string) => void }) {
  const title = s.title || "Untitled session";
  const line = rowLine(s);
  return (
    <Item label={`${title}, ${line}`} on={on} onPress={() => onOpen(s.id)}>
      <View style={styles.mark}>
        <StatusMark state={STATE[s.status ?? "idle"]} />
      </View>
      <View style={styles.grow}>
        <Text variant="callout" numberOfLines={1}>
          {title}
        </Text>
        <Text variant="caption" tone="textSubtle" numberOfLines={1}>
          {line}
        </Text>
      </View>
    </Item>
  );
}

function Group({ name, rows, open, onOpen, needs }: { name: string; rows: InboxSession[]; open: string; onOpen: (id: string) => void; needs?: boolean }) {
  const theme = useTheme();
  if (!rows.length) return null;
  return (
    <View style={{ gap: theme.space.xxs, marginTop: theme.space.lg }}>
      <Text variant="eyebrow" accessibilityRole="header" tone={needs ? "accentInk" : "textFaint"} style={{ paddingHorizontal: theme.space.md }}>
        {name}
      </Text>
      {rows.map((s) => (
        <Session key={s.id} s={s} on={s.id === open} onOpen={onOpen} />
      ))}
    </View>
  );
}

/** Who is signed in, and Sign out. */
function Account() {
  const theme = useTheme();
  const me = useAccountCall(askMe).answer;
  const askSignOut = useAskSignOut();
  const login = me.k === "done" ? me.value.login : "";
  if (!login) return null;
  return (
    <View style={[styles.item, { gap: theme.space.md, padding: theme.space.md, borderTopWidth: StyleSheet.hairlineWidth, borderColor: theme.color.borderSubtle }]}>
      <Icon name="user" size={20} tone="textMuted" />
      <Text variant="callout" numberOfLines={1} style={styles.grow}>
        {login}
      </Text>
      <Button label="Sign out" kind="ghost" small onPress={askSignOut} />
    </View>
  );
}

export function Sidebar() {
  const theme = useTheme();
  const router = useRouter();
  const path = usePathname();
  const link = useContext(LinkContext);
  const { signedIn } = useAccount();
  const inbox = useLink((s) => s.inbox);
  const canStart = useLink((s) => s.connected && s.places.length > 0);
  const { needs, working, recent, older } = inboxGroups(inbox);
  const open = /^\/s\/([^/]+)$/.exec(path)?.[1];
  const openId = open ? decodeURIComponent(open) : "";

  const onOpen = (id: string) => {
    if (link) openSession(link, id);
    router.navigate({ pathname: "/s/[session]", params: { session: id } });
  };

  return (
    <SafeAreaView edges={["top", "bottom", "left"]} style={[styles.bar, { width: SIDEBAR_WIDTH, borderRightWidth: StyleSheet.hairlineWidth, borderColor: theme.color.borderSubtle }]}>
      <ScrollView contentContainerStyle={{ padding: theme.space.lg, gap: theme.space.xxs }}>
        <Computer />
        <View accessibilityRole="tablist" style={{ gap: theme.space.xxs, marginTop: theme.space.lg }}>
          {PLACES.map((p) => {
            const count = p.to === "/" ? needs.length : 0;
            return (
              <Item key={p.to} label={count ? `${p.label}, ${count} need you` : p.label} on={path === p.to || (p.to === "/" && !!openId)} here={path === p.to} onPress={() => router.navigate(p.to)}>
                <Icon name={p.icon} size={20} tone="textMuted" />
                <Text variant="callout" style={styles.grow}>
                  {p.label}
                </Text>
                {count ? (
                  <Text variant="caption" style={{ color: theme.color[tokens.status.needsYou] }}>
                    {count}
                  </Text>
                ) : null}
              </Item>
            );
          })}
        </View>
        <View style={{ marginTop: theme.space.lg }}>
          <Button label="New session" icon="add01" kind="outline" disabled={!canStart} onPress={() => router.navigate("/new")} />
        </View>
        {inbox.length ? null : (
          <Text variant="callout" tone="textSubtle" style={{ padding: theme.space.md }}>
            No sessions yet
          </Text>
        )}
        <Group name="Needs you" needs rows={needs} open={openId} onOpen={onOpen} />
        <Group name="Working" rows={working} open={openId} onOpen={onOpen} />
        <Group name="Done" rows={recent} open={openId} onOpen={onOpen} />
        {older > 0 ? <Button label={`All sessions, ${older} older`} kind="ghost" small onPress={() => router.navigate("/")} /> : null}
      </ScrollView>
      {signedIn ? <Account /> : null}
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  bar: { flexShrink: 0 },
  item: { flexDirection: "row", alignItems: "center" },
  grow: { flex: 1, minWidth: 0 },
  mark: { width: 12, alignItems: "center" },
  dot: { width: 8, height: 8 },
});
