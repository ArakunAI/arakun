// The column on the left of a wide window (WIDE in pane.ts): the computer,
// New session, search and every session, with the screen in the pane next to
// it. A phone, and a narrower window, have the list as the first screen
// instead. docs/superpowers/specs/2026-12-26-web-app-design.md has the design.
import { usePathname, useRouter } from "expo-router";
import { useContext, useMemo, useRef, useState, type ComponentRef, type ReactNode } from "react";
import { Pressable, SectionList, StyleSheet, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { useAccount } from "../account/AccountProvider";
import type { AccountClient, SessionToken } from "../account/client";
import { useAccountCall, useAskSignOut } from "../account/useAccountCall";
import { agoText } from "../lib/format";
import { LinkContext, useLink } from "../lib/link";
import type { InboxSession } from "../lib/model";
import { useMuted } from "../lib/mute";
import { agentName } from "../lib/places";
import { setListPrefs, useListPrefs } from "../lib/listPrefs";
import { asksLine, inboxGroups, narrow, needsYou, shown } from "../lib/sessions";
import { asRow, folded, leads, workersLine, type Swarm } from "../lib/swarm";
import { openSession } from "../lib/start";
import { useTheme } from "../theme";
import { Button, Group, Icon, Loading, Row, Sheet, StatusMark, Text, toast, useFinePointer, type IconName, type SessionState, type PressState } from "../ui";
import { ComputerSwitcher } from "./AccountSheet";
import { moveFocus } from "./keys";
import { ListFilters } from "./ListFilters";
import { SIDEBAR_WIDTH } from "./pane";
import { RowSheet } from "./RowSheet";
import { SearchField } from "./SearchField";
import { Counts } from "./session/Entry";
import { changeWords, placeLine, useHeard } from "./SessionList";

const STATE: Record<NonNullable<InboxSession["status"]>, SessionState> = {
  working: "working",
  needs_input: "needsYou",
  error: "failed",
  idle: "done",
};

const WORD: Record<SessionState, string> = { working: "Working", needsYou: "Needs you", failed: "Failed", done: "Done" };

const PLACES: { to: "/automations" | "/usage" | "/settings"; label: string; icon: IconName }[] = [
  { to: "/automations", label: "Automations", icon: "flash" },
  { to: "/usage", label: "Plan limits", icon: "gauge" },
  { to: "/settings", label: "Settings", icon: "settings01" },
];

const askMe = (c: AccountClient, t: SessionToken) => c.me(t);

/** One line of the sidebar: lit while it is the screen in the pane, where a press on it does nothing. */
function Item({ label, on, onPress, onHold, children }: { label: string; on: boolean; onPress: () => void; onHold?: () => void; children: ReactNode }) {
  const theme = useTheme();
  const fine = useFinePointer();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      accessibilityState={{ selected: on }}
      onPress={on ? undefined : onPress}
      onLongPress={onHold}
      accessibilityActions={onHold ? [{ name: "longpress", label: "More" }] : undefined}
      onAccessibilityAction={(e) => e.nativeEvent.actionName === "longpress" && onHold?.()}
      style={({ pressed, hovered }: PressState) => [
        styles.item,
        {
          gap: theme.space.md,
          // A finger needs the height; a mouse gets more of the list.
          minHeight: fine ? theme.size.toolbar : theme.size.touch,
          paddingHorizontal: theme.space.md,
          paddingVertical: theme.space.xs,
          borderRadius: theme.radius.md,
          backgroundColor: on ? theme.color.fillSelected : pressed || hovered ? theme.color.fillHover : undefined,
        },
      ]}
    >
      {children}
    </Pressable>
  );
}

/** What the computer's name opens: the other computers, and the link to this one. */
function ComputerSheet({ close }: { close: () => void }) {
  const router = useRouter();
  const link = useContext(LinkContext);
  const { signedIn } = useAccount();
  return (
    <>
      <ComputerSwitcher close={close} />
      <Group>
        {signedIn ? (
          <Row
            icon="settings01"
            title="Manage computers"
            chevron
            onPress={() => {
              close();
              router.push("/computers");
            }}
          />
        ) : null}
        <Row
          icon="refresh01"
          title="Reconnect"
          onPress={() => {
            close();
            link?.retryNow();
            toast("Reconnecting");
          }}
        />
      </Group>
    </>
  );
}

/** The computer whose sessions these are, and whether it is there. */
function Computer() {
  const theme = useTheme();
  const [open, setOpen] = useState(false);
  const host = useLink((s) => s.host) || "This computer";
  const connected = useLink((s) => s.connected);
  const pcOffline = useLink((s) => s.pcOffline);
  const state = connected ? "Online" : pcOffline ? "Away" : "Reconnecting…";
  return (
    <>
      <Item label={`${host}, ${state}. Computers`} on={false} onPress={() => setOpen(true)}>
        <Icon name="computer" size={20} tone="textMuted" />
        <View style={styles.grow}>
          <Text variant="bodyStrong" numberOfLines={1}>
            {host}
          </Text>
          <Text variant="caption" tone="textSubtle">
            {state}
          </Text>
        </View>
        {connected ? <View style={[styles.dot, { backgroundColor: theme.color.success, borderRadius: theme.radius.sm }]} /> : null}
        <Icon name="arrow-down01" size={14} tone="textSubtle" />
      </Item>
      <Sheet open={open} title="Computers" onClose={() => setOpen(false)}>
        {open ? <ComputerSheet close={() => setOpen(false)} /> : null}
      </Sheet>
    </>
  );
}

/** Under a title: what it asks, or who runs it, and where. The heading over the row says its state, except a failure. */
function lineOf(s: InboxSession): string {
  const agent = s.agent ? agentName(s.agent) : "";
  const place = placeLine(s, true);
  if (s.status === "needs_input") return asksLine(s) || place;
  if (s.status === "error") return ["Failed", agent, place].filter(Boolean).join(" · ");
  if (s.status === "working") return [agent, place].filter(Boolean).join(" · ");
  // Only a search lists an archived session.
  return [s.settled ? "Archived" : "", agoText(s.updated ?? 0), place].filter(Boolean).join(" · ");
}

interface SessionProps {
  s: InboxSession;
  on: boolean;
  muted: boolean;
  onOpen: (id: string) => void;
  onHold: (s: InboxSession) => void;
  /** The workers folded under it, when it leads a swarm. */
  swarm?: Swarm;
}

function Session({ s, on, muted, onOpen, onHold, swarm }: SessionProps) {
  const theme = useTheme();
  const title = s.title || "Untitled session";
  // A captain's row is in its swarm's state, and counts its workers first.
  const shown = asRow(s, swarm);
  const captain = leads(s, swarm);
  const line = [swarm ? workersLine(swarm.workers) : "", lineOf(shown)].filter(Boolean).join(" · ");
  const state = STATE[shown.status ?? "idle"];
  // "Failed" is in the line already.
  const label = [title, state === "failed" ? "" : WORD[state], captain && !swarm ? "Captain" : "", line, muted ? "Muted" : "", changeWords(s)].filter(Boolean).join(", ");
  return (
    <Item label={label} on={on} onPress={() => onOpen(s.id)} onHold={() => onHold(s)}>
      <View style={styles.mark}>
        <StatusMark state={state} />
      </View>
      <View style={styles.grow}>
        {/* Wraps: with large text the change drops under the title before the title loses width. */}
        <View style={[styles.item, styles.wrap, { columnGap: theme.space.md }]}>
          <Text variant="callout" numberOfLines={1} style={styles.title}>
            {title}
          </Text>
          {muted ? <Icon name="notification-off01" size={12} tone="textFaint" /> : null}
          {captain ? <Icon name="steering" size={12} tone="textFaint" /> : null}
          <Counts added={s.added} removed={s.removed} />
        </View>
        <Text variant="caption" tone="textSubtle" numberOfLines={1}>
          {line}
        </Text>
      </View>
    </Item>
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
    <View style={[styles.item, { gap: theme.space.md, paddingLeft: theme.space.md }]}>
      <Icon name="user" size={18} tone="textMuted" />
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
  const fine = useFinePointer();
  const link = useContext(LinkContext);
  const { signedIn } = useAccount();
  const inbox = useLink((s) => s.inbox);
  const heard = useHeard();
  const muted = useMuted();
  const canStart = useLink((s) => s.connected && s.places.length > 0);
  const [query, setQuery] = useState("");
  const rows = useRef<ComponentRef<typeof View>>(null);
  const [unfolded, setUnfolded] = useState(false);
  const searching = !!query.trim();
  const open = /^\/s\/([^/]+)$/.exec(path)?.[1];
  const openId = open ? decodeURIComponent(open) : "";

  const host = useLink((s) => s.host);
  const { project, pins = NO_PINS } = useListPrefs(host);
  const [holding, setHolding] = useState<InboxSession | null>(null);
  // Workers go under their captain's row, which counts in its swarm's state.
  const fold = useMemo(() => folded(inbox), [inbox]);
  const filters = useMemo(() => narrow(fold.rows, (s) => ({ name: s.project, s: asRow(s, fold.swarms.get(s.id)) }), project), [fold, project]);
  const { sections, older } = useMemo(() => {
    // A search finds a worker too, on a row of its own.
    const status = (s: InboxSession) => (searching ? s : asRow(s, fold.swarms.get(s.id))).status;
    const waits = (s: InboxSession) => needsYou({ status: status(s) });
    // A search looks through every project. Without one, what needs you shows whatever project is picked: nothing here says a hidden one waits.
    const rows = searching ? shown(inbox, query) : filters.scope ? fold.rows.filter((s) => waits(s) || s.project === filters.scope) : filters.rows;
    // A pinned session that does not need you is under Pinned, however old.
    const pinned = rows.filter((s) => !waits(s) && pins.includes(s.id));
    const { needs, working, recent, older } = inboxGroups(rows.filter((s) => !pinned.includes(s)), status);
    return {
      // What a search finds always shows, however old.
      sections: [
        { name: "Needs you", data: needs },
        { name: "Pinned", data: pinned },
        { name: "Working", data: working },
        { name: "Done", data: searching || unfolded ? [...recent, ...older] : recent },
      ].filter((g) => g.data.length),
      older: searching ? 0 : older.length,
    };
  }, [inbox, fold, query, searching, unfolded, filters, pins]);

  const onOpen = (id: string) => {
    if (link) openSession(link, id);
    router.navigate({ pathname: "/s/[session]", params: { session: id } });
  };

  const quiet = (words: string) => (
    <Text variant="callout" tone="textSubtle" style={{ padding: theme.space.md }}>
      {words}
    </Text>
  );

  return (
    <SafeAreaView
      role="navigation"
      aria-label="Sessions"
      edges={["top", "bottom", "left"]}
      style={[styles.bar, { width: SIDEBAR_WIDTH, borderRightWidth: StyleSheet.hairlineWidth, borderColor: theme.color.borderSubtle }]}
    >
      <View style={{ padding: theme.space.lg, paddingBottom: theme.space.xs, gap: theme.space.md }}>
        <Computer />
        <Button label="New session" icon="add01" kind="outline" small={fine} disabled={!canStart} onPress={() => router.navigate("/new")} />
        <SearchField bar value={query} onChange={setQuery} onDown={() => moveFocus(rows.current, 1)} />
        {searching ? null : <ListFilters bar title="Projects" every="All projects" scopes={filters.scopes} scope={filters.scope} onScope={(name) => setListPrefs(host, { project: name || undefined })} />}
      </View>
      <View
        ref={rows}
        style={styles.list}
        onKeyDown={(e) => {
          const by = e.nativeEvent.key === "ArrowDown" ? 1 : e.nativeEvent.key === "ArrowUp" ? -1 : null;
          if (by && moveFocus(rows.current, by)) e.preventDefault();
        }}
      >
        <SectionList
          sections={sections}
          keyExtractor={(s) => s.id}
          style={styles.list}
          contentContainerStyle={{ paddingHorizontal: theme.space.lg, paddingBottom: theme.space.lg }}
          stickySectionHeadersEnabled={false}
          keyboardShouldPersistTaps="handled"
          renderSectionHeader={({ section }) => {
            const needs = section.name === "Needs you";
            return (
              <Text variant="eyebrow" accessibilityRole="header" tone={needs ? "accentInk" : "textFaint"} style={{ paddingHorizontal: theme.space.md, paddingTop: theme.space.lg, paddingBottom: theme.space.xs }}>
                {needs ? `${section.name} · ${section.data.length}` : section.name}
              </Text>
            );
          }}
          renderItem={({ item }) => (
            <Session s={item} on={item.id === openId} muted={muted.includes(item.id)} onOpen={onOpen} onHold={setHolding} swarm={searching ? undefined : fold.swarms.get(item.id)} />
          )}
          ListEmptyComponent={searching ? quiet(`No sessions match “${query.trim()}”`) : older ? undefined : heard ? quiet("No sessions yet") : <Loading what="Reading sessions" />}
          ListFooterComponent={
            older ? <Button label={unfolded ? "Show fewer" : `Show ${older} older`} kind="ghost" small onPress={() => setUnfolded(!unfolded)} /> : undefined
          }
          ListFooterComponentStyle={{ alignItems: "flex-start", paddingTop: theme.space.xs }}
        />
      </View>
      <RowSheet s={holding} link={link} onClose={() => setHolding(null)} />
      <View style={{ paddingHorizontal: theme.space.lg, paddingVertical: theme.space.md, gap: theme.space.xxs, borderTopWidth: StyleSheet.hairlineWidth, borderColor: theme.color.borderSubtle }}>
        {PLACES.map((p) => (
          <Item key={p.to} label={p.label} on={path === p.to || path.startsWith(`${p.to}/`)} onPress={() => router.navigate(p.to)}>
            <Icon name={p.icon} size={18} tone="textMuted" />
            <Text variant="callout" style={styles.grow}>
              {p.label}
            </Text>
          </Item>
        ))}
        {signedIn ? <Account /> : null}
      </View>
    </SafeAreaView>
  );
}

const NO_PINS: string[] = [];

const styles = StyleSheet.create({
  bar: { flexShrink: 0 },
  list: { flex: 1 },
  item: { flexDirection: "row", alignItems: "center" },
  wrap: { flexWrap: "wrap" },
  title: { flexGrow: 1, flexShrink: 1, flexBasis: "50%", minWidth: 0 },
  grow: { flex: 1, minWidth: 0 },
  mark: { width: 12, alignItems: "center" },
  dot: { width: 8, height: 8 },
});
