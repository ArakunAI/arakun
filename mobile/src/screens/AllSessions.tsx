// The sessions of every computer of the account in one list: what needs you
// first, from any of them, then each computer's own, with search above. A
// link is held to each online computer while the list shows (account/pool.ts);
// one that is not online only says when it was last seen, since reaching a
// sleeping cloud environment would wake it. Opening a session picks its
// computer, whose link is the one already up.
import { useRouter } from "expo-router";
import { useEffect, useMemo, useState, useSyncExternalStore } from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { useAccount } from "../account/AccountProvider";
import { pick, type Computer } from "../account/picked";
import { holdLink, peekLink, poolVersion, releaseLink, subscribePool } from "../account/pool";
import { useAccountCall } from "../account/useAccountCall";
import type { Link } from "../lib/link";
import type { InboxSession, LinkState } from "../lib/model";
import { connecting, listGroups } from "../lib/sessions";
import { openSession } from "../lib/start";
import { useTheme } from "../theme";
import { Empty, Failed, Loading, Text } from "../ui";
import { askComputers, seen } from "./Computers";
import { PageHead } from "./PageHead";
import { SearchField } from "./SearchField";
import { SessionGroup } from "./SessionList";

/** A computer of the account, with its link's state when one is up. */
export interface Place {
  computer: Computer;
  state: LinkState | null;
}

/** What needs you, newest first, from any computer; then each computer's other sessions, or what it says instead. */
export function allGroups(places: Place[], query = "") {
  const needs: { s: InboxSession; computer: Computer }[] = [];
  const computers: { computer: Computer; rows: InboxSession[]; line: string }[] = [];
  let found = 0;
  for (const { computer, state } of places) {
    if (!state) {
      // Not online: no link, so nothing to search; left out while searching.
      if (!query.trim()) computers.push({ computer, rows: [], line: seen(computer) });
      continue;
    }
    const g = listGroups(state.inbox, query);
    found += g.found;
    for (const s of g.needs) needs.push({ s, computer });
    const rows = [...g.projects.flatMap((p) => p.rows), ...g.loose];
    let line = "";
    if (!state.inbox.length) line = state.connected ? "No sessions yet" : connecting({ pcOffline: state.pcOffline, host: state.host }, computer.name);
    if (query.trim() && !rows.length) continue;
    computers.push({ computer, rows, line });
  }
  needs.sort((a, b) => (b.s.updated ?? 0) - (a.s.updated ?? 0));
  // The ones not online, with nothing to show but when they were seen, go last.
  const offline = (c: { computer: Computer }) => (places.find((p) => p.computer === c.computer)?.state ? 0 : 1);
  computers.sort((a, b) => offline(a) - offline(b));
  return { needs, computers, found };
}

/** Holds a link to each online computer of `list` while it shows; the places, with each link's state. */
function usePlaces(list: Computer[] | null): { places: Place[]; links: Map<string, Link> } {
  const { session, signedIn } = useAccount();
  const online = useMemo(() => (list ?? []).filter((c) => c.online), [list]);
  useEffect(() => {
    if (!session || !signedIn) return;
    for (const c of online) holdLink(c, session);
    return () => {
      for (const c of online) releaseLink(c.label);
    };
  }, [session, signedIn, online]);
  // A link that comes or goes, and anything a link hears, draws the list again.
  const version = useSyncExternalStore(subscribePool, poolVersion);
  const links = useMemo(() => {
    void version;
    const m = new Map<string, Link>();
    for (const c of online) {
      const l = peekLink(c.label);
      if (l) m.set(c.label, l);
    }
    return m;
  }, [online, version]);
  const [, redraw] = useState(0);
  useEffect(() => {
    const offs = [...links.values()].map((l) => l.subscribe(() => redraw((n) => n + 1)));
    return () => offs.forEach((off) => off());
  }, [links]);
  const places = (list ?? []).map((computer) => ({ computer, state: links.get(computer.label)?.getState() ?? null }));
  return { places, links };
}

export function AllSessions() {
  const theme = useTheme();
  const router = useRouter();
  const { answer, retry } = useAccountCall(askComputers);
  const list = answer.k === "done" ? answer.value : null;
  const { places, links } = usePlaces(list);
  const [query, setQuery] = useState("");

  // Its computer becomes the one picked, so the session screen and Back find it.
  const open = (computer: Computer, id: string) => {
    const link = links.get(computer.label);
    if (!link) return;
    pick(computer);
    openSession(link, id);
    router.push({ pathname: "/s/[session]", params: { session: id } });
  };

  let body;
  if (answer.k === "loading") body = <Loading what="Reading your computers" />;
  else if (answer.k === "failed") body = <Failed title="Your computers didn't load" why={answer.why} onRetry={retry} />;
  else if (answer.k === "blocked") body = <Failed title="This account can't use the relay" why={answer.why} />;
  else if (!places.length) body = <Empty title="No computers yet" hint="Sign in to Arakun on your computer. Signed in already? Turn on its Phone tab." icon="computer" />;
  else {
    const { needs, computers, found } = allGroups(places, query);
    const mutedOn = (c: Computer) => links.get(c.label)?.getState().me?.muted ?? [];
    const byId = new Map(needs.map((n) => [n.s.id, n.computer]));
    body =
      query.trim() && !found ? (
        <Empty icon="search01" title={`No sessions match “${query.trim()}”`} />
      ) : (
        <>
          {needs.length ? (
            <SessionGroup
              name="Needs you"
              needs
              rows={needs.map((n) => n.s)}
              muted={needs.flatMap((n) => (mutedOn(n.computer).includes(n.s.id) ? [n.s.id] : []))}
              where={(s) => byId.get(s.id)?.name ?? ""}
              onOpen={(id) => {
                const c = byId.get(id);
                if (c) open(c, id);
              }}
            />
          ) : null}
          {computers.map(({ computer, rows, line }) => (
            <View key={computer.label}>
              <SessionGroup name={computer.name} mixed rows={rows} muted={mutedOn(computer)} onOpen={(id) => open(computer, id)} />
              {line ? (
                <Text variant="callout" tone="textSubtle" style={{ paddingHorizontal: theme.space.xxs, marginTop: rows.length ? theme.space.sm : 0 }}>
                  {line}
                </Text>
              ) : null}
            </View>
          ))}
        </>
      );
  }

  return (
    <SafeAreaView edges={["top"]} style={styles.page}>
      <PageHead title="All computers" />
      {list?.length ? <SearchField value={query} onChange={setQuery} /> : null}
      <ScrollView
        keyboardShouldPersistTaps="handled"
        keyboardDismissMode="on-drag"
        contentContainerStyle={[styles.grow, { paddingHorizontal: theme.space.xl, paddingBottom: theme.space.xxxl }]}
      >
        {body}
      </ScrollView>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  page: { flex: 1 },
  grow: { flexGrow: 1 },
});
