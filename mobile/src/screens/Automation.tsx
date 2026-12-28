// One automation: its switch, Run now, and its History, read only. A run that
// started a session opens it. What its steps say stays on the computer.
import { useLocalSearchParams, useRouter } from "expo-router";
import { useEffect, useState, type ReactElement } from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { pick } from "../account/picked";
import { blocked, runLine, runMark, runWord, type AutomationRun } from "../lib/automations";
import type { LinkEvent } from "../lib/model";
import { openSession } from "../lib/start";
import { useTheme } from "../theme";
import { Button, Empty, Failed, Group, HoldButton, Loading, OfflineBanner, Row, Sheet, Text, toast, Toggle } from "../ui";
import { placeNote } from "./Automations";
import { useAutomationPlaces, useLastHeard, useNow, useWatched } from "./automationPlaces";
import { seen } from "./Computers";
import { PageHead } from "./PageHead";

/** What to say of how Run now went; empty when the History shows it. */
export function ranLine(e: Extract<LinkEvent, { type: "ran" }>): string {
  if (e.error) return e.error;
  if (e.gone) return "This automation was removed";
  if (e.run?.state === "skipped") return e.run.why ? `Skipped: ${e.run.why}` : "Skipped";
  if (e.run?.state === "queued") return "It runs when its turn comes";
  return "";
}

export function Automation() {
  const theme = useTheme();
  const router = useRouter();
  const now = useNow();
  const params = useLocalSearchParams<{ id: string; on?: string }>();
  const id = Number(params.id);
  const { places, answer, retry } = useAutomationPlaces();
  const lastHeard = useLastHeard(places);
  // A computer paired without the relay names itself in no notice.
  const place = places.find((p) => p.label === params.on) ?? (params.on ? undefined : places[0]);
  const link = place?.link ?? null;
  useWatched([link], id);

  const [asked, setAsked] = useState(false);
  // The pull request the person is asked to merge.
  const [merging, setMerging] = useState<number | null>(null);
  useEffect(() => {
    if (!link) return;
    return link.subscribeEvents((e) => {
      // A run asked for before the link broke gets no answer.
      if (e.type === "linked") {
        setAsked(false);
        setMerging(null);
      }
      if (e.type !== "ran" || e.id !== id) return;
      setAsked(false);
      const line = ranLine(e);
      if (line) toast(line);
    });
  }, [link, id]);

  const state = place?.state;
  const connected = !!state?.connected;
  const history = state?.automation?.id === id ? state.automation : null;
  const a = (state?.automations?.list ?? lastHeard(place?.label ?? "") ?? []).find((r) => r.id === id);

  const open = (run: AutomationRun) => {
    if (!link || !run.session) return;
    if (place?.computer) pick(place.computer);
    openSession(link, run.session);
    router.push({ pathname: "/s/[session]", params: { session: run.session } });
  };
  const run = () => {
    setMerging(null);
    setAsked(true);
    link?.send({ type: "automation_run", id });
  };
  const stuck = a && place ? blocked(a, place.name) : null;
  const again = () => (link ? link.retryNow() : retry());

  let instead: ReactElement | null = null;
  if (!place) {
    if (answer.k === "loading") instead = <Loading what="Reading automations" />;
    else if (answer.k === "failed" || answer.k === "blocked") instead = <Failed title="Your computers didn't load" why={answer.why} onRetry={retry} />;
    else instead = <Empty title="That computer isn't in your account any more" icon="computer" />;
  } else if (history?.gone || (connected && state?.automations && !state.automations.cannot && !a)) instead = <Empty title="This automation was removed" icon="flash" />;
  else if (!a) {
    if (state?.automations?.cannot) instead = <Empty title={placeNote(place)} icon="flash" />;
    else if (!state || state.pcOffline !== null) instead = <Failed title={`Couldn't reach ${place.name}`} why={place.computer && !state ? seen(place.computer) : placeNote(place)} onRetry={again} />;
    else instead = <Loading what="Reading automations" />;
  }
  return (
    <SafeAreaView edges={["top"]} style={styles.page}>
      <PageHead title={a?.name ?? "Automation"} />
      {a && place ? <OfflineBanner line={connected ? "" : placeNote(place)} note="What you see may be out of date." /> : null}
      <ScrollView contentContainerStyle={[styles.grow, { padding: theme.space.xl, gap: theme.space.xl, paddingBottom: theme.space.xxxl }]}>
        {instead ?? (a && place ? (
          <>
            <Group label={[place.name, a.project].filter(Boolean).join(" · ")}>
              {a.by_hand ? (
                <Row title="By hand" detail="Runs only when you start it" />
              ) : (
                <Toggle title={a.on ? "On" : "Off"} detail={a.trigger} on={a.on} disabled={!connected} onChange={(on) => link?.send({ type: "automation_on", id, on })} />
              )}
              {stuck ? <Row title={stuck.title} detail={stuck.detail} danger={stuck.wrong} /> : null}
            </Group>
            <Button
              label="Run now"
              icon="play"
              busy={asked && connected}
              disabled={!connected || a.needs_pull}
              onPress={() => (a.merges ? setMerging(a.merges) : run())}
            />
            {a.needs_pull ? (
              <Text variant="callout" tone="textSubtle">
                Run this one from Arakun on the computer, where you choose the pull request.
              </Text>
            ) : null}
            {a.merges ? <MergeSheet number={a.merges} open={connected && merging === a.merges} onClose={() => setMerging(null)} onYes={run} /> : null}
            <History runs={history?.runs ?? null} connected={connected} now={now} onOpen={open} />
          </>
        ) : null)}
      </ScrollView>
    </SafeAreaView>
  );
}

/** Asks before a run that merges a pull request, with the hold that allows a permission. */
function MergeSheet({ number, open, onClose, onYes }: { number: number; open: boolean; onClose: () => void; onYes: () => void }) {
  const theme = useTheme();
  return (
    <Sheet open={open} title={`Merge #${number} now?`} onClose={onClose}>
      <Text tone="textMuted">Run now does not wait for its checks.</Text>
      <View style={[styles.answers, { gap: theme.space.md }]}>
        <Button kind="outline" label="Cancel" onPress={onClose} />
        {/* Another pull request starts another hold. */}
        <HoldButton key={number} verb={`merge #${number}`} onDone={onYes} />
      </View>
    </Sheet>
  );
}

function History({ runs, connected, now, onOpen }: { runs: AutomationRun[] | null; connected: boolean; now: number; onOpen: (run: AutomationRun) => void }) {
  if (!runs) return connected ? <Loading what="Reading its history" /> : null;
  if (!runs.length) {
    return (
      <Group label="History">
        <Row title="Not run yet" />
      </Group>
    );
  }
  return (
    <Group label="History">
      {runs.map((run) => {
        const detail = [runLine(run, now), run.why].filter(Boolean).join("\n");
        const opens = !!run.session && connected;
        return <Row key={run.id} state={runMark(run)} title={runWord(run)} detail={detail} chevron={opens} onPress={opens ? () => onOpen(run) : undefined} />;
      })}
    </Group>
  );
}

const styles = StyleSheet.create({
  page: { flex: 1 },
  grow: { flexGrow: 1 },
  answers: { flexDirection: "row", alignItems: "center" },
});
