// One session: what it said, what it asks, and the box to answer in. The
// parts live next to this file; this screen holds what they share (the
// draft, what is on its way, the sheet on top) and talks to the link. A port
// of the phone page's routes/session.tsx.

import { useLocalSearchParams, useRouter } from "expo-router";
import { useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, type ComponentRef } from "react";
import { KeyboardAvoidingView, Platform, StyleSheet, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { readCommands } from "../../lib/complete";
import { keepDraft, loadDraft } from "../../lib/drafts";
import type { SessionStatus } from "../../lib/format";
import { LinkContext, useLink, type Link } from "../../lib/link";
import type { ClientMessage, Session } from "../../lib/model";
import { useListPrefs } from "../../lib/listPrefs";
import { setMuted, useCanMute, useMuted } from "../../lib/mute";
import { offlineLine, offlineSince } from "../../lib/offline";
import { agentName } from "../../lib/places";
import { listed, needsYou, waiting } from "../../lib/sessions";
import { sendShot, type Shot } from "../../lib/shots";
import { openSession } from "../../lib/start";
import { useOnScreen } from "../../push/onScreen";
import { useTheme } from "../../theme";
import { Empty, feel, Group, IconButton, Loading, OfflineBanner, Row, Sheet, Status, Text, toast, type SessionState } from "../../ui";
import { usePaneGutter, useSide } from "../pane";
import { Asks } from "./Asks";
import { PANEL_WIDTH } from "./ChangesPanel";
import { Composer } from "./Composer";
import { ChangesChip, EntryContext } from "./Entry";
import { useOpens } from "./Opens";
import { Pending, sentId, usePending, type PendingMessage } from "./Pending";
import { MOST_SHOTS, pickShots } from "./pickShots";
import { usePictures } from "./pictures";
import { CutsSheets, type CutsOpen } from "./Shortcuts";
import { usageSummary } from "./StopRow";
import { BackgroundLine, SubagentContext } from "./Subagents";
import { SwarmLinks } from "./Swarm";
import { Transcript, type TranscriptHandle } from "./Transcript";

// The session this screen shows, while it is mounted. Leaving closes the
// session on the computer, but only once it is sure the screen is not back
// for the same one: StrictMode unmounts and mounts again at once, and a
// notification can move the screen straight to another session.
let shown: string | null = null;

function useOpen(link: Link, id: string) {
  useEffect(() => {
    shown = id;
    // A row tap has opened it already; a notification has not.
    if (link.getState().session?.id !== id) openSession(link, id);
    return () => {
      shown = null;
      setTimeout(() => {
        if (shown !== id && link.getState().session?.id === id) link.send({ type: "close" });
      }, 0);
    };
  }, [link, id]);
}

/** Back to the list, or to it anew when the session was the first screen. */
function useBack() {
  const router = useRouter();
  return useCallback(() => (router.canGoBack() ? router.back() : router.replace("/")), [router]);
}

const STATE: Record<SessionStatus, SessionState> = {
  working: "working",
  needs_input: "needsYou",
  error: "failed",
  idle: "done",
};

// What the banner adds in a session: nothing written here is lost.
const WAITS = "What you write waits here and goes out when it is back.";

// How long a connected computer may take to send a session before the
// screen takes it as gone. One that does not know it says so at once; this
// is for one too old to answer at all.
export const GONE_AFTER_MS = 15_000;

export function SessionScreen() {
  const { session: id } = useLocalSearchParams<{ session: string }>();
  const link = useContext(LinkContext);
  if (!link || !id) return null;
  return <Opened key={id} link={link} id={id} />;
}

/** True once `waiting` has held for GONE_AFTER_MS; false again when it stops, so a reconnect waits anew. */
function useLate(waiting: boolean) {
  const [late, setLate] = useState(false);
  const [was, setWas] = useState(waiting);
  if (was !== waiting) {
    setWas(waiting);
    if (!waiting) setLate(false);
  }
  useEffect(() => {
    if (!waiting) return;
    const timer = setTimeout(() => setLate(true), GONE_AFTER_MS);
    return () => clearTimeout(timer);
  }, [waiting]);
  return late;
}

/** The banner while the computer is away, on every state of the screen. */
function Banner({ link }: { link: Link }) {
  const connected = useLink((st) => st.connected);
  const host = useLink((st) => st.host);
  const pcOffline = useLink((st) => st.pcOffline);
  const waking = useLink((st) => st.waking);
  const wakeRefused = useLink((st) => st.wakeRefused);
  const since = offlineSince(link, connected);
  return <OfflineBanner line={connected ? "" : offlineLine({ pcOffline, host, waking, wakeRefused }, since)} note={WAITS} />;
}

function Opened({ link, id }: { link: Link; id: string }) {
  useOpen(link, id);
  useOnScreen(id);
  const s = useLink((st) => (st.session?.id === id ? st.session : null));
  const connected = useLink((st) => st.connected);
  const late = useLate(connected && !s?.loaded && !s?.gone);
  // One view per session: its draft and waiting messages are read once, on mount.
  if (s?.loaded) return <SessionView key={s.id} link={link} s={s} />;
  return <Waiting link={link} gone={!!s?.gone || late} />;
}

/** Before the session came: a loader, or why it will not come and the way back. */
function Waiting({ link, gone }: { link: Link; gone: boolean }) {
  const theme = useTheme();
  const side = useSide();
  const back = useBack();
  return (
    <SafeAreaView edges={["top", "bottom"]} style={styles.page}>
      <Banner link={link} />
      {side ? null : (
        <View style={[styles.line, { padding: theme.space.lg }]}>
          <IconButton icon="arrow-left01" label="Back" onPress={back} />
        </View>
      )}
      {gone ? (
        <Empty title="This session is gone" hint="It was deleted, or it is on another computer." action={{ label: "Back to sessions", onPress: back }} />
      ) : (
        <Loading what="Reading the session" />
      )}
    </SafeAreaView>
  );
}

/**
 * What the composer completes: the session's commands, and the files of its
 * folder `place`, asked for on the first `@` (again after a reconnect, if
 * they had not come).
 */
function useCompletions(link: Link, place: string | undefined, connected: boolean) {
  const raw = useLink((st) => st.commands);
  const commands = useMemo(() => readCommands(raw), [raw]);
  const got = useLink((st) => st.files);
  const mine = place && got?.place === place ? got : null;
  const asked = useRef<string | null>(null);
  useEffect(() => {
    if (!connected) asked.current = null;
  }, [connected]);
  const onNeedFiles = useCallback(() => {
    if (!place || !connected || asked.current === place) return;
    asked.current = place;
    link.send({ type: "list_files", place });
  }, [link, place, connected]);
  return { commands, files: mine?.files ?? null, filesCut: mine?.more ?? false, onNeedFiles };
}

function SessionView({ link, s }: { link: Link; s: Session }) {
  const theme = useTheme();
  const back = useBack();
  const side = useSide();
  const row = useLink((st) => st.inbox.find((r) => r.id === s.id));
  const connected = useLink((st) => st.connected);
  const muted = useMuted().includes(s.id);
  const canMute = useCanMute();
  const [draft, setDraftState] = useState(() => loadDraft(s.id));
  const [shots, setShots] = useState<Shot[]>([]);
  const [cuts, setCuts] = useState<CutsOpen>(null);
  // Answered here; the card goes before the computer says so.
  const [answered, setAnswered] = useState<string[]>([]);
  const [askedOlder, setAskedOlder] = useState<number | null>(null);
  const { pending, add, drop, take } = usePending(link, s);
  const transcript = useRef<TranscriptHandle>(null);
  const send = useCallback((m: ClientMessage) => link.send(m), [link]);
  const completions = useCompletions(link, row?.place, connected);
  // Where holding Back leads: the other sessions that need you, then the pinned ones.
  const router = useRouter();
  const host = useLink((st) => st.host);
  const inbox = useLink((st) => st.inbox);
  const pins = useListPrefs(host).pins;
  const others = useMemo(() => {
    // What the list has under Needs you, so a worker that failed is not one of them.
    const needs = waiting(inbox).filter((r) => r.id !== s.id);
    const pinned = listed(inbox).filter((r) => r.id !== s.id && !needsYou(r) && pins?.includes(r.id));
    return [...needs, ...pinned];
  }, [inbox, pins, s.id]);
  const [jumping, setJumping] = useState(false);
  const jump = (id: string) => {
    setJumping(false);
    openSession(link, id);
    // In place of this one: Back still goes to the list.
    router.replace({ pathname: "/s/[session]", params: { session: id } });
  };

  const setDraft = (text: string) => {
    setDraftState(text);
    keepDraft(s.id, text);
  };

  // The list's row knows the title and the status first.
  const title = row?.title || s.title;
  const status = row?.status ?? s.status;
  const place = row ? (row.project ?? "") + (row.env && row.env !== row.project ? ` · ${row.env}` : "") : s.place;
  const live = useMemo(() => ({ ...s, title, status, place }), [s, title, status, place]);
  const changesButton = useRef<ComponentRef<typeof View>>(null);
  const backToButton = useCallback(() => {
    if (Platform.OS === "web") changesButton.current?.focus();
  }, []);
  const opens = useOpens(link, live, connected, backToButton);
  const gutter = usePaneGutter(opens.beside ? PANEL_WIDTH : 0);
  // While the agent works, the stop row carries the cost.
  const sub = [place, s.agent ? agentName(s.agent) : "", status !== "working" ? usageSummary(s) : ""].filter(Boolean).join(" · ");
  const changes = s.changes as { files?: number; added?: number; removed?: number } | undefined;
  const chip = changes?.files ? (
    <ChangesChip
      ref={changesButton}
      bar={side}
      open={opens.changesOpen}
      edits={{ files: changes.files, added: changes.added ?? 0, removed: changes.removed ?? 0 }} label={`${changes.files} file${changes.files === 1 ? "" : "s"}${side ? "" : " changed"}`}
    />
  ) : null;

  // An answer only counts once the computer has it: offline it stays, and says why.
  const stillLinked = () => {
    // Asked now: a secret that went to the keychain first answers some time after its tap.
    if (link.getState().connected) return true;
    feel("error");
    toast("Not connected. Try again once it reconnects.");
    return false;
  };

  // Out to the computer, or held here until it is back, under a new id the
  // computer names if it does not get there.
  // Out to the computer, or held here until it is back: `typed` with the
  // photos `pics`, under a new id the computer names if it does not get there.
  const deliver = (typed: string, pics: Shot[] = [], now?: boolean) => {
    // Without the computer the message waits on the phone and goes out on
    // reconnect; photos cannot, they need the link now.
    const queued = !connected;
    if (queued && pics.length) {
      feel("error");
      toast("Photos wait for a connection");
      return false;
    }
    const sent = sentId();
    const msg: ClientMessage = { type: "send", session: s.id, text: typed, sent };
    if (now) msg.now = true;
    if (pics.length) {
      msg.uploads = pics.map((sh, i) => {
        const up = `${Date.now()}-${i}-${Math.random().toString(36).slice(2, 7)}`;
        sendShot(sh, up, s.id, send);
        return up;
      });
      if (!typed) msg.text = pics.length === 1 ? "(photo)" : `(${pics.length} photos)`;
    }
    if (!queued) send(msg);
    add({ text: String(msg.text), after: s.from + s.entries.length, queued, sent });
    // A cloud environment that sleeps wakes for it; the message goes once it is back.
    if (queued) link.wake();
    transcript.current?.scrollToEnd();
    return true;
  };

  const submit = ({ now, text }: { now?: boolean; text?: string }) => {
    const body = (text ?? draft).trim();
    // A shortcut that sends goes without the photos waiting in the box.
    const pics = text === undefined ? shots : [];
    if (!body && !pics.length) return;
    if (now && !stillLinked()) return;
    if (!deliver(body, pics, now)) return;
    feel("light");
    if (text === undefined) {
      setDraft("");
      setShots([]);
    }
  };

  const addShots = (more: Shot[]) => setShots((had) => [...had, ...more].slice(0, MOST_SHOTS));
  const area = useRef<ComponentRef<typeof View>>(null);
  const dropping = usePictures({ area, room: MOST_SHOTS - shots.length, add: addShots });

  // A message that did not reach a server's session goes again, as new.
  const retry = (p: PendingMessage) => {
    if (p.sent && take(p.sent)) deliver(p.text);
  };

  // Or back into the box, after anything written there.
  const takeBackUnsent = (p: PendingMessage) => {
    if (!p.sent || !take(p.sent)) return;
    setDraft(draft.trim() ? `${draft.trimEnd()}\n\n${p.text}` : p.text);
  };

  const cancel = () => {
    if (!stillLinked()) return;
    // The queue waits, paused, as Esc leaves it in the app.
    send({ type: "cancel", session: s.id, keep_queue: true });
    feel("light");
    toast("Stopping…");
  };

  // Out of the queue and into the box, after anything written there.
  const takeBack = (index: number, text: string) => {
    if (!stillLinked()) return;
    send({ type: "unqueue", session: s.id, index, text });
    drop(text);
    setDraft(draft.trim() ? `${draft.trimEnd()}\n\n${text}` : text);
  };

  const resumeQueue = () => {
    if (!stillLinked()) return;
    send({ type: "resume_queue", session: s.id });
  };

  const loadOlder = useCallback(() => {
    if (s.from === 0) return;
    setAskedOlder(s.from);
    send({ type: "entries", session: s.id, from: Math.max(0, s.from - 100), to: s.from });
  }, [send, s.id, s.from]);
  // Asked for what comes before `from`; the answer moves `from`.
  const loadingOlder = askedOlder === s.from;

  // Retry and Take back read the state of the moment they are tapped.
  const unsent = useRef({ retry, takeBack: takeBackUnsent });
  useLayoutEffect(() => {
    unsent.current = { retry, takeBack: takeBackUnsent };
  });
  // Stable, so typing in the box does not draw the transcript again.
  const pendingNode = useMemo(
    () => <Pending pending={pending} queued={s.queue} onRetry={(p) => unsent.current.retry(p)} onTakeBack={(p) => unsent.current.takeBack(p)} />,
    [pending, s.queue],
  );
  const keepAsCut = useCallback((text: string) => setCuts({ kind: "cut", seed: { text }, fromList: false }), []);

  const answer = (m: ClientMessage, key: string) => {
    if (!stillLinked()) return false;
    send(m);
    setAnswered((a) => [...a, key]);
    return true;
  };

  return (
    <SafeAreaView ref={area} edges={["top", "bottom"]} style={[styles.page, styles.beside]}>
      <KeyboardAvoidingView style={styles.page} behavior={Platform.OS === "ios" ? "padding" : undefined}>
        <Banner link={link} />
        <View
          style={[
            styles.line,
            {
              gap: theme.space.md,
              paddingHorizontal: side ? theme.space.xl : theme.space.lg,
              paddingVertical: theme.space.md,
              borderBottomWidth: StyleSheet.hairlineWidth,
              borderBottomColor: theme.color.borderSubtle,
            },
          ]}
        >
          {side ? null : (
            <IconButton icon="arrow-left01" label="Back" onPress={back} onLongPress={others.length ? () => setJumping(true) : undefined} holdLabel="Go to another session" />
          )}
          <View style={[styles.grow, { gap: theme.space.xxs }]}>
            <Text variant="headline" accessibilityRole="header" numberOfLines={1}>
              {title || "New session"}
            </Text>
            <View style={[styles.line, { gap: theme.space.md }]}>
              {/* Said when it changes, as the phone page's live status. */}
              <View accessibilityLiveRegion="polite">
                <Status state={STATE[status] ?? "done"} />
              </View>
              {sub ? (
                // Two lines: one cut the agent off after a long branch.
                <Text variant="callout" tone="textFaint" numberOfLines={2} style={styles.grow}>
                  {sub}
                </Text>
              ) : null}
            </View>
          </View>
          {side && chip ? <EntryContext.Provider value={opens.header}>{chip}</EntryContext.Provider> : null}
          {canMute ? (
            <IconButton icon={muted ? "notification-off01" : "notification01"} label={muted ? "Unmute" : "Mute"} onPress={() => void setMuted(link, s.id, !muted)} />
          ) : null}
          <IconButton icon="preference-horizontal" label="Model and reasoning" onPress={opens.openSettings} />
        </View>
        <EntryContext.Provider value={opens.handlers}>
          {chip && !side ? <View style={{ paddingHorizontal: theme.space.xl, paddingVertical: theme.space.sm }}>{chip}</View> : null}
          <SwarmLinks id={s.id} onOpen={jump} />
          <SubagentContext.Provider value={opens.inSession}>
            <Transcript ref={transcript} session={s} gutter={gutter} loadingOlder={loadingOlder} onLoadOlder={loadOlder} pending={pendingNode} onHoldBubble={keepAsCut} />
          </SubagentContext.Provider>
        </EntryContext.Provider>
        <View style={{ paddingHorizontal: gutter, gap: side ? theme.space.sm : 0 }}>
          <Asks session={live} place={place} onAnswer={answer} answered={answered} />
          <BackgroundLine subagents={opens.subagents} status={status} />
          <Composer
            session={live}
            draft={draft}
            setDraft={setDraft}
            onSubmit={submit}
            onCancel={cancel}
            onTakeBack={takeBack}
            onResumeQueue={resumeQueue}
            onOpenCuts={() => setCuts({ kind: "cuts" })}
            shots={shots}
            onAddShots={() => void pickShots(MOST_SHOTS - shots.length).then(addShots)}
            dropping={dropping}
            onRemoveShot={(i) => setShots((had) => had.filter((_, j) => j !== i))}
            {...completions}
          />
        </View>
      </KeyboardAvoidingView>
      {opens.beside}
      <Sheet open={jumping} title="Go to" onClose={() => setJumping(false)}>
        {jumping ? (
          <Group>
            {others.map((r) => (
              <Row
                key={r.id}
                title={r.title || "Untitled session"}
                detail={[needsYou(r) ? "Needs you" : "Pinned", r.project].filter(Boolean).join(" · ")}
                onPress={() => jump(r.id)}
              />
            ))}
          </Group>
        ) : null}
      </Sheet>
      <CutsSheets open={cuts} setOpen={setCuts} />
      {opens.layer}
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  page: { flex: 1, minWidth: 0 },
  // The changes stand to the right of the session.
  beside: { flexDirection: "row" },
  line: { flexDirection: "row", alignItems: "center" },
  grow: { flex: 1, minWidth: 0 },
});
