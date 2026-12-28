// The automations of every computer of the account, grouped by computer and
// project: what starts each one, how its last run went, and its switch. A row
// opens its History (Automation.tsx). They are made and changed in Arakun on
// the computer.
import { useRouter } from "expo-router";
import type { ReactElement } from "react";
import { ScrollView, StyleSheet } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { automationRoute, byProject, lastLine, runMark, type AutomationRow } from "../lib/automations";
import { connecting } from "../lib/sessions";
import { useTheme } from "../theme";
import { Empty, Failed, Group, IconButton, Loading, Row, SwitchRow } from "../ui";
import { useAutomationPlaces, useLastHeard, useNow, useWatched, type AutomationPlace } from "./automationPlaces";
import { seen } from "./Computers";
import { PageHead } from "./PageHead";

/** Why a computer has no rows to show; empty while it has. */
export function placeNote(p: AutomationPlace): string {
  if (!p.state) return p.computer ? `Can't be reached. ${seen(p.computer)}` : "Can't be reached";
  const a = p.state.automations;
  if (a?.cannot === "old") return `Update Arakun on ${p.name} to see its automations here`;
  if (a?.cannot === "server") return `${p.name} needs an Arakun update to run automations`;
  if (!p.state.connected) return connecting({ pcOffline: p.state.pcOffline, host: p.state.host || p.name }, p.computer ? p.name : null);
  if (!a) return "Reading automations";
  return a.list.length ? "" : "No automations yet";
}

export function Automations() {
  const theme = useTheme();
  const router = useRouter();
  const now = useNow();
  const { places, answer, retry } = useAutomationPlaces();
  const lastHeard = useLastHeard(places);
  useWatched(places.map((p) => p.link));

  const rowsOf = (p: AutomationPlace) => p.state?.automations?.list ?? lastHeard(p.label) ?? [];
  const reached = (p: AutomationPlace) => !!p.state?.connected;
  const refresh = () => {
    if (answer.k === "failed") retry();
    for (const p of places) {
      if (reached(p)) p.link?.send({ type: "automations" });
      else p.link?.retryNow();
    }
  };

  const groups: ReactElement[] = [];
  const notes: ReactElement[] = [];
  for (const p of places) {
    const away = !reached(p);
    const rows = rowsOf(p);
    for (const g of byProject(rows)) {
      const label = [p.name, g.project, away ? "can't be reached" : ""].filter(Boolean).join(" · ");
      groups.push(
        <Group key={`${p.label}/${g.project ?? ""}`} label={label}>
          {g.rows.map((a) => (
            <AutomationLine key={a.id} a={a} now={now} away={away} onOpen={() => router.push(automationRoute(a.id, p.label))} onTurn={(on) => p.link?.send({ type: "automation_on", id: a.id, on })} />
          ))}
        </Group>,
      );
    }
    if (!rows.length) {
      notes.push(
        <Group key={p.label} label={p.name}>
          <Row title={placeNote(p)} />
        </Group>,
      );
    }
  }

  // With one computer, or none that has any, the whole page says it.
  let instead: ReactElement | null = null;
  if (!groups.length) {
    const waiting = places.some((p) => p.state && (p.state.connected ? !p.state.automations : p.state.pcOffline === null));
    const cannot = places.length === 1 ? places[0].state?.automations?.cannot : undefined;
    const only = places.length === 1 ? places[0] : null;
    if (answer.k === "loading" || waiting) instead = <Loading what={places.length === 1 ? placeNote(places[0]) || "Reading automations" : "Reading automations"} />;
    else if (answer.k === "blocked") instead = <Failed title="This account can't use the relay" why={answer.why} />;
    else if (answer.k === "failed" && !places.some(reached)) instead = <Failed title="Your computers didn't load" why={answer.why} onRetry={retry} />;
    else if (!places.length) instead = <Empty title="No computers yet" hint="Sign in to Arakun on your computer. Signed in already? Turn on its Phone tab." icon="computer" />;
    else if (only && !reached(only)) instead = <Failed title={`Couldn't reach ${only.name}`} why={only.computer && !only.state ? seen(only.computer) : placeNote(only)} onRetry={only.link ? refresh : retry} />;
    else if (only && cannot) instead = <Empty title={placeNote(only)} icon="flash" />;
    else if (places.every((p) => reached(p) && !p.state?.automations?.cannot)) instead = <Empty title="No automations yet" hint="Make one in Arakun on your computer, in the Automations tab." icon="flash" />;
  }
  return (
    <SafeAreaView edges={["top"]} style={styles.page}>
      <PageHead title="Automations" place>
        <IconButton icon="refresh01" label="Refresh" onPress={refresh} />
      </PageHead>
      <ScrollView contentContainerStyle={[styles.grow, { padding: theme.space.xl, gap: theme.space.xl, paddingBottom: theme.space.xxxl }]}>
        {instead ?? [...groups, ...notes]}
      </ScrollView>
    </SafeAreaView>
  );
}

function AutomationLine({ a, now, away, onOpen, onTurn }: { a: AutomationRow; now: number; away: boolean; onOpen: () => void; onTurn: (on: boolean) => void }) {
  // The switch turns at once, before the computer sends its list again.
  const never = a.on ? a.never : undefined;
  return (
    <SwitchRow
      title={a.name}
      detail={never ?? a.trigger}
      wrong={!!never}
      state={a.last ? runMark(a.last) : undefined}
      line={lastLine(a, now)}
      onPress={onOpen}
      // Only you start one that runs by hand: nothing to turn off.
      {...(a.by_hand ? {} : { on: a.on, onChange: onTurn })}
      disabled={away}
      faint={away}
    />
  );
}

const styles = StyleSheet.create({
  page: { flex: 1 },
  grow: { flexGrow: 1 },
});
