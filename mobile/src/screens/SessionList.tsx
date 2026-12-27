// The home screen: one list of the computer's sessions, as docs/design.md
// "Navigation on mobile" has it. What needs you comes first, then what works,
// then what is done under the day it ended, with search above. The
// computer's name is the title.

import { useRouter } from "expo-router";
import { useContext, useEffect, useMemo, useState } from "react";
import { Platform, Pressable, RefreshControl, SectionList, StyleSheet, View } from "react-native";
import { SafeAreaView, useSafeAreaInsets } from "react-native-safe-area-context";

import { useAccount } from "../account/AccountProvider";
import { usePicked } from "../account/picked";
import { useAccountCall } from "../account/useAccountCall";
import { ago, agoText, clock } from "../lib/format";
import { LinkContext, useLink, type Link } from "../lib/link";
import type { InboxSession } from "../lib/model";
import { useMuted } from "../lib/mute";
import { offlineLine, offlineSince } from "../lib/offline";
import { agentName } from "../lib/places";
import { answerOnce } from "../lib/reply";
import { setListPrefs, useListPrefs } from "../lib/listPrefs";
import { asksLine, connecting, connectingHint, narrow, noneLine, shown, stateGroups, type StateGroup } from "../lib/sessions";
import { asRow, folded, leads, workersLine, type Swarm } from "../lib/swarm";
import { openSession } from "../lib/start";
import { isOnScreen } from "../push/onScreen";
import { textStyles, tokens, useTheme } from "../theme";
import { Button, Empty, Failed, feel, HoldButton, Icon, Loading, OfflineBanner, Sheet, Spinner, StatusMark, Text, toast, type SessionState, type PressState } from "../ui";
import { AccountButton, ComputerSwitcher } from "./AccountSheet";
import { askComputers } from "./Computers";
import { ListFilters } from "./ListFilters";
import { PlusButton } from "./PlusButton";
import { RowSheet } from "./RowSheet";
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
  /** Held: what can be done with it shows. */
  onHold?: (s: InboxSession) => void;
  /** The workers folded under it, when it leads a swarm. */
  swarm?: Swarm;
}

/** What a captain's row adds for a screen reader, and under its line: its workers, or that it leads. "" for any other session. */
function swarmWords(s: InboxSession, swarm?: Swarm): string {
  if (swarm) return workersLine(swarm.workers);
  return leads(s) ? "Captain" : "";
}

/** What a held row offers, for a screen reader, which has no hold: the same sheet as an action of the row. */
function held(s: InboxSession, onHold?: (s: InboxSession) => void) {
  if (!onHold) return {};
  return {
    onLongPress: () => onHold(s),
    accessibilityActions: [{ name: "longpress", label: "More" }],
    onAccessibilityAction: (e: { nativeEvent: { actionName: string } }) => {
      if (e.nativeEvent.actionName === "longpress") onHold(s);
    },
  };
}

/** What a row says under or after its title: its computer, state and place. No heading names the project, so the row does. */
function lineOf(s: InboxSession, where?: string): string {
  return [where, rowLine(s), placeLine(s, true)].filter(Boolean).join(" · ");
}

/** A session in the list: its mark, title and change, "Failed" when it failed, and its line. */
export function SessionRow({ s, muted, onOpen, where, onHold, swarm }: SessionRowProps) {
  const theme = useTheme();
  // A captain's row is in its swarm's state: working until its workers have finished.
  const shown = asRow(s, swarm);
  const status = shown.status ?? "idle";
  const title = s.title || "Untitled session";
  const line = lineOf(shown, where);
  const failed = status === "error";
  const swarmLine = swarmWords(s, swarm);
  const label = [title, failed ? "Failed" : "", muted ? "Muted" : "", line, swarmLine, changeWords(s)].filter(Boolean).join(", ");
  return (
    <Pressable
      testID={`row-${s.id}`}
      accessibilityRole="button"
      accessibilityLabel={label}
      onPress={() => onOpen(s.id)}
      {...held(s, onHold)}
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
        {/* With workers, the line that counts them carries the helm. */}
        {swarmLine && !swarm ? (
          <View style={styles.level}>
            <Icon name="steering" size={12} tone="textFaint" />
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
      {swarm ? (
        <View style={[styles.line, styles.answers, { gap: theme.space.sm, paddingLeft: MARK + theme.space.md }]}>
          <Icon name="steering" size={12} tone="textFaint" />
          <Text variant="callout" tone="textSubtle" numberOfLines={1} style={styles.grow}>
            {swarmLine}
          </Text>
        </View>
      ) : null}
    </Pressable>
  );
}

/**
 * A finished session: one line with its title, where it ran and how long
 * ago, so a screen holds twice as many as cards would. The state is in the
 * heading over it.
 */
export function DoneRow({ s, muted, onOpen, where, onHold, swarm }: SessionRowProps) {
  const theme = useTheme();
  const title = s.title || "Untitled session";
  const place = [where, placeLine(s, true)].filter(Boolean).join(" · ");
  const swarmLine = swarmWords(s, swarm);
  return (
    <Pressable
      testID={`row-${s.id}`}
      accessibilityRole="button"
      accessibilityLabel={[title, muted ? "Muted" : "", lineOf(s, where), swarmLine, changeWords(s)].filter(Boolean).join(", ")}
      onPress={() => onOpen(s.id)}
      {...held(s, onHold)}
      style={({ pressed, hovered }: PressState) => [
        styles.flat,
        styles.wrap,
        {
          columnGap: theme.space.md,
          minHeight: theme.size.touch,
          paddingVertical: theme.space.xs,
          paddingHorizontal: theme.space.xxs,
          borderColor: theme.color.borderSubtle,
          backgroundColor: pressed || hovered ? theme.color.fillHover : undefined,
        },
      ]}
    >
      {/* Wraps: with large text the place and the age drop under the title. */}
      <Text variant="body" numberOfLines={1} style={styles.title}>
        {title}
      </Text>
      {muted ? <Icon name="notification-off01" size={12} tone="textFaint" /> : null}
      {s.settled ? (
        <Text variant="caption" tone="textFaint">
          Archived
        </Text>
      ) : null}
      {swarmLine ? <Icon name="steering" size={12} tone="textFaint" /> : null}
      {swarm ? (
        <Text variant="caption" tone="textSubtle" numberOfLines={1}>
          {swarmLine}
        </Text>
      ) : null}
      {place ? (
        <Text variant="callout" tone="textSubtle" numberOfLines={1} style={styles.place}>
          {place}
        </Text>
      ) : null}
      <Text variant="caption" tone="textFaint">
        {ago(s.updated ?? 0)}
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

/** The heading over a group of sessions; what needs you and what works say how many. */
export function GroupHead({ group }: { group: Pick<StateGroup<unknown>, "name" | "count" | "needs"> }) {
  const theme = useTheme();
  return (
    <View testID={`group-${group.name}`} style={{ paddingTop: theme.space.xl, paddingBottom: theme.space.sm }}>
      <Text variant="eyebrow" accessibilityRole="header" tone={group.needs ? "accentInk" : "textFaint"} style={{ paddingHorizontal: theme.space.xxs }}>
        {group.count ? `${group.name} · ${group.count}` : group.name}
      </Text>
    </View>
  );
}

/** The space between two cards. Flat rows have a line of their own. */
export function RowGap({ section }: { section: Pick<StateGroup<unknown>, "flat"> }) {
  const theme = useTheme();
  return section.flat ? null : <View style={{ height: theme.space.sm }} />;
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
function Nothing({ query, narrowed, onClear }: { query: string; narrowed: string; onClear: () => void }) {
  const inbox = useLink((s) => s.inbox);
  if (!useHeard()) return <Reaching />;
  if (!inbox.length) return <Empty title="No sessions yet" hint="Start one with +, or on the computer." />;
  // The filters left nothing: say which, with the way back to everything.
  if (!query.trim() && narrowed) return <Empty icon="filter" title={narrowed} action={{ label: "Clear filters", onPress: onClear }} />;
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
  const [allDone, setAllDone] = useState(false);
  const since = offlineSince(link, connected);
  const offline = connected ? "" : offlineLine({ pcOffline, host, waking, wakeRefused }, since);
  const { refreshing, refresh } = useRefresh(link, inbox);

  const searching = !!query.trim();
  const prefs = useListPrefs(host);
  const show = prefs.show ?? "all";
  const pins = prefs.pins ?? NO_PINS;
  const [holding, setHolding] = useState<InboxSession | null>(null);
  // Workers go under their captain's row, which counts in its swarm's state.
  const fold = useMemo(() => folded(inbox), [inbox]);
  const filters = useMemo(() => narrow(fold.rows, (s) => ({ name: s.project, s: asRow(s, fold.swarms.get(s.id)) }), prefs.project, show), [fold, prefs.project, show]);
  const { sections, older, archived, found } = useMemo(() => {
    // A search looks through everything, whatever the filters say, and what it finds always shows, however old: a worker too, on a row of its own.
    const rows = searching ? shown(inbox, query) : filters.rows;
    const of = (s: InboxSession) => (searching ? s : asRow(s, fold.swarms.get(s.id)));
    let { groups, older } = stateGroups(rows, of, { all: searching || allDone, pins });
    // Nothing from this week: the older ones are the list, not a button under an empty screen.
    if (!groups.length && older) ({ groups, older } = stateGroups(rows, of, { all: true, pins }));
    // Archived sessions are finished ones, of the project picked.
    const old = searching || show === "needs" || show === "working" ? [] : inbox.filter((s) => s.settled && (!filters.scope || s.project === filters.scope));
    if (unfolded && old.length) groups.push({ name: "Archived", flat: true, data: old });
    return { sections: groups, older, archived: old.length, found: rows.length };
  }, [inbox, fold, query, searching, filters, show, allDone, unfolded, pins]);
  const narrowed = show !== "all" || filters.scope ? noneLine(show, show === "needs" ? "" : filters.scope) : "";
  const clear = () => setListPrefs(host, { project: undefined, show: "all" });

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
      {searching ? (
        found ? (
          <Text variant="callout" tone="textSubtle" accessibilityLiveRegion="polite" style={{ paddingHorizontal: side + theme.space.xxs, paddingTop: theme.space.md }}>
            {`${found} ${found === 1 ? "session matches" : "sessions match"} “${query.trim()}”`}
          </Text>
        ) : null
      ) : filters.counts.all || narrowed ? (
        <ListFilters
          title="Projects"
          every="All projects"
          scopes={filters.scopes}
          scope={filters.scope}
          onScope={(project) => setListPrefs(host, { project: project || undefined })}
          states={{ show, counts: filters.counts, onShow: (next) => setListPrefs(host, { show: next }) }}
        />
      ) : null}
      {/* A list that draws only the rows near the screen: an inbox can hold hundreds. */}
      <SectionList
        testID="sessions"
        sections={sections}
        keyExtractor={(s) => s.id}
        renderSectionHeader={({ section }) => <GroupHead group={section} />}
        renderItem={({ item, section }) => {
          const swarm = searching ? undefined : fold.swarms.get(item.id);
          if (section.flat) return <DoneRow s={item} muted={muted.includes(item.id)} onOpen={open} onHold={setHolding} swarm={swarm} />;
          const call = link ? askedCall(item) : null;
          // Keyed by the request: a new one starts with its buttons, whatever the last one was doing.
          if (link && call) return <AskRow key={call} s={item} call={call} muted={muted.includes(item.id)} onOpen={open} link={link} />;
          return <SessionRow s={item} muted={muted.includes(item.id)} onOpen={open} onHold={setHolding} swarm={swarm} />;
        }}
        ItemSeparatorComponent={RowGap}
        ListEmptyComponent={<Nothing query={query} narrowed={narrowed} onClear={clear} />}
        ListFooterComponent={
          <>
            {older || allDone ? <Button label={allDone ? "Show fewer" : `Show ${older} older`} kind="ghost" small onPress={() => setAllDone(!allDone)} /> : null}
            {archived ? <Button label={unfolded ? "Hide archived" : `Show ${archived} archived`} kind="ghost" small onPress={() => setUnfolded(!unfolded)} /> : null}
          </>
        }
        ListFooterComponentStyle={{ alignItems: "flex-start", paddingTop: theme.space.lg, gap: theme.space.xs }}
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
      <RowSheet s={holding} link={link} onClose={() => setHolding(null)} />
      <View style={[styles.fab, { right: side, bottom: Math.max(insets.bottom, theme.space.xl) + theme.space.md }]}>
        <PlusButton />
      </View>
    </SafeAreaView>
  );
}

const NO_PINS: string[] = [];

const styles = StyleSheet.create({
  page: { flex: 1 },
  row: { borderWidth: StyleSheet.hairlineWidth },
  flat: { flexDirection: "row", alignItems: "center", borderBottomWidth: StyleSheet.hairlineWidth },
  // Under half the row: the title keeps the rest.
  place: { flexShrink: 1, maxWidth: "45%" },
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
