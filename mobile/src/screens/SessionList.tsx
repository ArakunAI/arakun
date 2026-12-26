// The home screen: one list of the computer's sessions, as docs/design.md
// "Navigation on mobile" has it. What needs you comes first, then the rest
// by project, with search above. The computer's name is the title.

import { useRouter } from "expo-router";
import { useContext, useEffect, useMemo, useState } from "react";
import { Platform, Pressable, RefreshControl, SectionList, StyleSheet, View } from "react-native";
import { SafeAreaView, useSafeAreaInsets } from "react-native-safe-area-context";

import { useAccount } from "../account/AccountProvider";
import { usePicked } from "../account/picked";
import { useAccountCall } from "../account/useAccountCall";
import { agoText, clock } from "../lib/format";
import { LinkContext, useLink, type Link } from "../lib/link";
import type { InboxSession } from "../lib/model";
import { useMuted } from "../lib/mute";
import { offlineLine, offlineSince } from "../lib/offline";
import { agentName } from "../lib/places";
import { answerOnce } from "../lib/reply";
import { asksLine, connecting, connectingHint, listGroups } from "../lib/sessions";
import { openSession } from "../lib/start";
import { isOnScreen } from "../push/onScreen";
import { textStyles, tokens, useTheme } from "../theme";
import { Button, Empty, Failed, feel, HoldButton, Icon, Loading, OfflineBanner, Sheet, Spinner, StatusMark, Text, toast, type SessionState, type PressState } from "../ui";
import { AccountButton, ComputerSwitcher } from "./AccountSheet";
import { askComputers } from "./Computers";
import { PlusButton } from "./PlusButton";
import { SearchField } from "./SearchField";
import { Counts } from "./session/Entry";

const STATE: Record<NonNullable<InboxSession["status"]>, SessionState> = {
  working: "working",
  needs_input: "needsYou",
  error: "failed",
  idle: "done",
};

// The status mark's width, kept free on a done row too, so every title starts on one edge.
const MARK = 8;

/** The line under a row's title: the state's word first, then what it asks, who runs it or when. */
export function rowLine(s: InboxSession, now?: number): string {
  const agent = s.agent ? agentName(s.agent) : "";
  const when = agoText(s.updated ?? 0, now);
  switch (s.status ?? "idle") {
    case "needs_input":
      return ["Needs you", asksLine(s)].filter(Boolean).join(" · ");
    case "working":
      return ["Working", agent].filter(Boolean).join(" · ");
    case "error":
      return [agent, when].filter(Boolean).join(" · ");
    default:
      // Only a search, or the archived ones unfolded, lists an archived session.
      return [s.settled ? "Archived" : "Done", when].filter(Boolean).join(" · ");
  }
}

/**
 * Where a session runs, at the end of its line: its environment when that is
 * not the project's own folder, after the project when the rows around it are
 * of several (`mixed`). "" when the heading over the row says it all.
 */
export function placeLine(s: Pick<InboxSession, "project" | "env">, mixed = false): string {
  const env = s.env && s.env !== s.project ? s.env : "";
  return [mixed ? (s.project ?? "") : "", env].filter(Boolean).join(" · ");
}

/** "24 lines added, 6 removed", for a screen reader; "" when nothing changed. */
export function changeWords(s: Pick<InboxSession, "added" | "removed">): string {
  const lines = (n: number) => `${n} line${n === 1 ? "" : "s"}`;
  if (s.added && s.removed) return `${lines(s.added)} added, ${s.removed} removed`;
  if (s.added) return `${lines(s.added)} added`;
  return s.removed ? `${lines(s.removed)} removed` : "";
}

export interface SessionRowProps {
  s: InboxSession;
  muted: boolean;
  onOpen: (id: string) => void;
  /** Its computer, first in the line, in a list of several computers. */
  where?: string;
  /** The rows around it are of several projects: the line names its own. */
  mixed?: boolean;
}

/** A session in the list: its mark, title and change, "Failed" when it failed, and its line. */
export function SessionRow({ s, muted, onOpen, where, mixed }: SessionRowProps) {
  const theme = useTheme();
  const status = s.status ?? "idle";
  const title = s.title || "Untitled session";
  const line = [where, rowLine(s), placeLine(s, mixed)].filter(Boolean).join(" · ");
  const failed = status === "error";
  const label = [title, failed ? "Failed" : "", muted ? "Muted" : "", line, changeWords(s)].filter(Boolean).join(", ");
  return (
    <Pressable
      testID={`row-${s.id}`}
      accessibilityRole="button"
      accessibilityLabel={label}
      onPress={() => onOpen(s.id)}
      style={({ pressed, hovered }: PressState) => [
        styles.row,
        {
          gap: theme.space.xxs,
          paddingVertical: theme.space.md,
          paddingHorizontal: theme.space.lg,
          minHeight: theme.size.touch,
          borderRadius: theme.radius.lg,
          backgroundColor: pressed ? theme.color.fillHover : hovered ? theme.color.fillSelected : theme.color.raised,
          // What needs you is the one row outlined in amber.
          borderColor: status === "needs_input" ? theme.color[tokens.status.needsYou] : theme.color.borderSubtle,
        },
      ]}
    >
      {/* Wraps: with large text the change drops under the title before the title loses width. */}
      <View style={[styles.line, styles.wrap, { columnGap: theme.space.md }]}>
        <View style={styles.mark}>
          <StatusMark state={STATE[status]} />
        </View>
        <Text variant="bodyStrong" numberOfLines={2} style={styles.title}>
          {title}
        </Text>
        {muted ? (
          <View style={styles.level}>
            <Icon name="notification-off01" size={12} tone="textFaint" />
          </View>
        ) : null}
        {s.added || s.removed ? (
          <View style={styles.level}>
            <Counts added={s.added} removed={s.removed} />
          </View>
        ) : null}
        {failed ? (
          <Text variant="callout" tone="error">
            Failed
          </Text>
        ) : null}
      </View>
      <Text variant="callout" tone="textSubtle" numberOfLines={2} style={{ paddingLeft: MARK + theme.space.md }}>
        {line}
      </Text>
    </Pressable>
  );
}

/** The request a row can answer in place: a permission the computer named. Null for a question, a secret, or an older computer. */
export function askedCall(s: InboxSession): string | null {
  return s.status === "needs_input" && s.asks?.kind === "permission" && s.asks.call ? s.asks.call : null;
}

/**
 * A session that waits on a permission: what it asks, with Deny and Hold to
 * allow under it, so it is answered without opening the session, as a notice
 * and the watch answer it. The top of the card opens the session. The two
 * answers are the request's once options; "always" is only in the session.
 */
export function AskRow({ s, call, muted, onOpen, link }: { s: InboxSession; call: string; muted: boolean; onOpen: (id: string) => void; link: Link }) {
  const theme = useTheme();
  const connected = useLink((st) => st.connected);
  const [sending, setSending] = useState(false);
  const title = s.title || "Untitled session";
  const what = s.asks?.text ?? "";
  const who = [`${s.agent ? agentName(s.agent) : "The agent"} asks permission`, placeLine(s, true)].filter(Boolean).join(" · ");
  const indent = MARK + theme.space.md;

  const answer = async (want: "allow" | "deny") => {
    if (sending) return;
    setSending(true);
    // Allow was felt when its hold completed.
    if (want === "deny") feel("light");
    const out = await answerOnce(link, { session: s.id, call }, want, () => isOnScreen(s.id));
    // Sent: the card stays as it is until the computer's list drops the request.
    if (out === "done") return;
    setSending(false);
    if (out === "offline") feel("error");
    toast(out === "answered" ? "Already answered" : "Not sent. Open the session to answer.");
  };

  return (
    <View
      style={[
        styles.row,
        { borderRadius: theme.radius.lg, backgroundColor: theme.color.raised, borderColor: theme.color[tokens.status.needsYou], paddingBottom: theme.space.lg },
      ]}
    >
      <Pressable
        testID={`row-${s.id}`}
        accessibilityRole="button"
        accessibilityLabel={[title, muted ? "Muted" : "", who, what].filter(Boolean).join(", ")}
        onPress={() => onOpen(s.id)}
        style={({ pressed, hovered }: PressState) => [
          { gap: theme.space.xs, paddingTop: theme.space.md, paddingBottom: theme.space.lg, paddingHorizontal: theme.space.lg, borderRadius: theme.radius.lg },
          (pressed || hovered) && { backgroundColor: theme.color.fillHover },
        ]}
      >
        <View style={[styles.line, { columnGap: theme.space.md }]}>
          <View style={styles.mark}>
            <StatusMark state="needsYou" />
          </View>
          <Text variant="bodyStrong" numberOfLines={2} style={styles.grow}>
            {title}
          </Text>
          {muted ? (
            <View style={styles.level}>
              <Icon name="notification-off01" size={12} tone="textFaint" />
            </View>
          ) : null}
        </View>
        <Text variant="callout" tone="textSubtle" numberOfLines={2} style={{ paddingLeft: indent }}>
          {who}
        </Text>
        <View
          style={{
            marginLeft: indent,
            marginTop: theme.space.xs,
            paddingVertical: theme.space.md,
            paddingHorizontal: theme.space.lg,
            borderRadius: theme.radius.md,
            backgroundColor: theme.color.sunk,
          }}
        >
          {/* One line: a long command is read whole in the session. */}
          <Text variant="code" tone="textMuted" numberOfLines={1}>
            {what}
          </Text>
        </View>
      </Pressable>
      <View style={[styles.line, styles.answers, { gap: theme.space.md, paddingLeft: theme.space.lg + indent, paddingRight: theme.space.lg, minHeight: theme.size.touch + theme.space.xs }]}>
        {sending ? (
          <>
            <Spinner />
            <Text variant="callout" tone="textSubtle" accessibilityLiveRegion="polite">
              Sending
            </Text>
          </>
        ) : (
          <>
            <Button kind="outline" label="Deny" accessibilityLabel={`Deny, ${title}`} disabled={!connected} onPress={() => void answer("deny")} />
            <HoldButton subject={title} disabled={!connected} onDone={() => void answer("allow")} />
          </>
        )}
      </View>
    </View>
  );
}

/** The heading over a group of sessions; what needs you says how many. */
function GroupHead({ name, needs, count }: { name: string; needs?: boolean; count: number }) {
  const theme = useTheme();
  return (
    <Text variant="eyebrow" accessibilityRole="header" tone={needs ? "accentInk" : "textFaint"} style={{ paddingHorizontal: theme.space.xxs }}>
      {needs ? `${name} · ${count}` : name}
    </Text>
  );
}

/** A heading and its sessions; `where` names each row's computer, in a list of several. */
export function SessionGroup({
  name,
  needs,
  mixed = needs,
  rows,
  muted,
  onOpen,
  where,
}: {
  name: string;
  needs?: boolean;
  /** The rows are of several projects. What needs you always is. */
  mixed?: boolean;
  rows: InboxSession[];
  muted: string[];
  onOpen: (id: string) => void;
  where?: (s: InboxSession) => string;
}) {
  const theme = useTheme();
  return (
    <View testID={`group-${name}`} style={{ marginTop: theme.space.xl, gap: theme.space.sm }}>
      <GroupHead name={name} needs={needs} count={rows.length} />
      {rows.map((s) => (
        <SessionRow key={s.id} s={s} muted={muted.includes(s.id)} onOpen={onOpen} where={where?.(s)} mixed={mixed} />
      ))}
    </View>
  );
}

/** Whether the computer has said anything yet: it names itself with its first list. */
export function useHeard(): boolean {
  return useLink((s) => !!s.host || s.inbox.length > 0);
}

/** Before the computer is heard: its list is on the way, or it is away. */
export function Reaching() {
  const link = useContext(LinkContext);
  const connected = useLink((s) => s.connected);
  const host = useLink((s) => s.host);
  const pcOffline = useLink((s) => s.pcOffline);
  // The native app's link goes through the relay to the computer picked.
  const through = usePicked();
  if (pcOffline)
    return (
      <Failed
        title={`Couldn't reach ${host || "the computer"}`}
        why={`Arakun on it has been away since ${clock(pcOffline)}.`}
        onRetry={() => link?.retryNow()}
      />
    );
  return connected ? (
    <Loading what="Reading sessions" />
  ) : (
    <Loading what={connecting({ pcOffline, host }, through?.name)} hint={connectingHint(through ? true : undefined)} />
  );
}

/** Why the list has no rows: it is still coming, the computer is away, or there are none. */
function Nothing({ query }: { query: string }) {
  const inbox = useLink((s) => s.inbox);
  if (!useHeard()) return <Reaching />;
  if (!inbox.length) return <Empty title="No sessions yet" hint="Start one with +, or on the computer." />;
  // Every one is archived: the button under this unfolds them.
  if (!query.trim()) return <Empty title="No open sessions" hint="Start one with +, or on the computer." />;
  // What found nothing, with no button: the search box is the way out.
  return <Empty icon="search01" title={`No sessions match “${query.trim()}”`} />;
}

// How long a pull waits for the computer's list before the spinner goes;
// the banner says what is wrong by then.
export const REFRESH_WAIT_MS = 8000;

/** Pulling the list down: the link starts over, and the spinner stays until a list comes. */
function useRefresh(link: Link | null, inbox: InboxSession[]) {
  // The list as it was when the pull asked; a new one ends the wait.
  const [asked, setAsked] = useState<InboxSession[] | null>(null);
  useEffect(() => {
    if (!asked) return;
    const timer = setTimeout(() => setAsked(null), REFRESH_WAIT_MS);
    return () => clearTimeout(timer);
  }, [asked]);
  return {
    refreshing: asked === inbox,
    refresh: () => {
      if (!link) return;
      setAsked(inbox);
      link.retryNow();
    },
  };
}

/** The computer's name over the list. With several computers it is the button that switches between them. */
function Title({ name }: { name: string }) {
  const theme = useTheme();
  const { signedIn } = useAccount();
  const computers = useAccountCall(askComputers).answer;
  const [open, setOpen] = useState(false);
  const title = (
    <Text variant="largeTitle" accessibilityRole="header" numberOfLines={1} style={styles.shrink}>
      {name}
    </Text>
  );
  if (!signedIn || computers.k !== "done" || computers.value.length < 2) return <View style={styles.grow}>{title}</View>;
  return (
    <View style={styles.grow}>
      <Pressable
        accessibilityRole="button"
        accessibilityLabel={`${name}, switch computers`}
        accessibilityState={{ expanded: open }}
        onPress={() => setOpen(true)}
        style={({ pressed }) => [styles.line, styles.name, { gap: theme.space.sm }, pressed && styles.pressed]}
      >
        {title}
        <Icon name="arrow-down01" size={20} tone="textSubtle" />
      </Pressable>
      <Sheet open={open} title="Computers" onClose={() => setOpen(false)}>
        {open ? <ComputerSwitcher close={() => setOpen(false)} /> : null}
      </Sheet>
    </View>
  );
}

interface Section {
  name: string;
  needs?: boolean;
  mixed?: boolean;
  data: InboxSession[];
}

export function SessionList() {
  const theme = useTheme();
  const router = useRouter();
  const insets = useSafeAreaInsets();
  const link = useContext(LinkContext);
  const inbox = useLink((s) => s.inbox);
  const connected = useLink((s) => s.connected);
  const host = useLink((s) => s.host);
  const pcOffline = useLink((s) => s.pcOffline);
  const waking = useLink((s) => s.waking);
  const wakeRefused = useLink((s) => s.wakeRefused);
  const muted = useMuted();
  const [query, setQuery] = useState("");
  const [unfolded, setUnfolded] = useState(false);
  const since = offlineSince(link, connected);
  const offline = connected ? "" : offlineLine({ pcOffline, host, waking, wakeRefused }, since);
  const { refreshing, refresh } = useRefresh(link, inbox);

  const { sections, archived } = useMemo(() => {
    const { needs, projects, loose, archived } = listGroups(inbox, query);
    const sections: Section[] = [
      { name: "Needs you", needs: true, mixed: true, data: needs },
      ...projects.map((p) => ({ name: p.name || "No project", data: p.rows })),
      { name: "Other", data: loose },
      { name: "Archived", mixed: true, data: unfolded ? archived : [] },
    ].filter((g) => g.data.length);
    return { sections, archived: archived.length };
  }, [inbox, query, unfolded]);

  // Through the link first, so the session screen finds it open.
  const open = (id: string) => {
    if (link) openSession(link, id);
    router.push({ pathname: "/s/[session]", params: { session: id } });
  };

  const side = theme.space.xl;
  return (
    <SafeAreaView edges={["top"]} style={styles.page}>
      <OfflineBanner line={offline} />
      <View style={[styles.head, { gap: theme.space.md, paddingHorizontal: side, paddingTop: theme.space.xs, paddingBottom: theme.space.md }]}>
        <Title name={host || "Sessions"} />
        <AccountButton />
      </View>
      <SearchField value={query} onChange={setQuery} />
      {/* A list that draws only the rows near the screen: an inbox can hold hundreds. */}
      <SectionList
        testID="sessions"
        sections={sections}
        keyExtractor={(s) => s.id}
        renderSectionHeader={({ section }) => (
          <View testID={`group-${section.name}`} style={{ paddingTop: theme.space.xl, paddingBottom: theme.space.sm }}>
            <GroupHead name={section.name} needs={section.needs} count={section.data.length} />
          </View>
        )}
        renderItem={({ item, section }) => {
          const call = link ? askedCall(item) : null;
          // Keyed by the request: a new one starts with its buttons, whatever the last one was doing.
          if (link && call) return <AskRow key={call} s={item} call={call} muted={muted.includes(item.id)} onOpen={open} link={link} />;
          return <SessionRow s={item} muted={muted.includes(item.id)} onOpen={open} mixed={section.mixed} />;
        }}
        ItemSeparatorComponent={() => <View style={{ height: theme.space.sm }} />}
        ListEmptyComponent={<Nothing query={query} />}
        ListFooterComponent={
          archived ? <Button label={unfolded ? "Hide archived" : `Show ${archived} archived`} kind="ghost" small onPress={() => setUnfolded(!unfolded)} /> : undefined
        }
        ListFooterComponentStyle={{ alignItems: "flex-start", paddingTop: theme.space.lg }}
        // A heading that stayed at the top would lie over the rows: it has no ground of its own.
        stickySectionHeadersEnabled={false}
        keyboardShouldPersistTaps="handled"
        keyboardDismissMode="on-drag"
        // The browser's own reload does this on the web.
        refreshControl={
          Platform.OS === "web" ? undefined : <RefreshControl refreshing={refreshing} onRefresh={refresh} tintColor={theme.color.link} colors={[theme.color.link]} />
        }
        // The last row clears the +, which floats over the end of the list.
        contentContainerStyle={[styles.fill, { paddingHorizontal: side, paddingBottom: theme.space.xxxl * 3 }]}
      />
      <View style={[styles.fab, { right: side, bottom: Math.max(insets.bottom, theme.space.xl) + theme.space.md }]}>
        <PlusButton />
      </View>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  page: { flex: 1 },
  row: { borderWidth: StyleSheet.hairlineWidth },
  line: { flexDirection: "row", alignItems: "flex-start" },
  wrap: { flexWrap: "wrap" },
  answers: { alignItems: "center" },
  // Level with the first line of the title.
  mark: { width: MARK, height: textStyles.bodyStrong.lineHeight, justifyContent: "center" },
  level: { height: textStyles.bodyStrong.lineHeight, justifyContent: "center" },
  // Half the row at least: what follows it wraps before the title gets narrower.
  title: { flexGrow: 1, flexShrink: 1, flexBasis: "50%", minWidth: 0 },
  grow: { flexGrow: 1, flexShrink: 1, minWidth: 0 },
  shrink: { flexShrink: 1, minWidth: 0 },
  fill: { flexGrow: 1 },
  name: { alignItems: "center", alignSelf: "flex-start", maxWidth: "100%" },
  pressed: { opacity: 0.6 },
  fab: { position: "absolute" },
  head: { flexDirection: "row", alignItems: "center" },
});
