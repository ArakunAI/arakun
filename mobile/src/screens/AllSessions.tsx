// The sessions of every computer of the account in one list, in the order of
// the home screen: what needs you first, from any of them, then what works
// and what is done, each row naming its computer, with search above. A
// link is held to each online computer while the list shows (account/pool.ts);
// one that is not online only says when it was last seen, since reaching a
// sleeping cloud environment would wake it. Opening a session picks its
// computer, whose link is the one already up.
import { useRouter } from "expo-router";
import { useEffect, useMemo, useState, useSyncExternalStore } from "react";
import { SectionList, StyleSheet, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { useAccount } from "../account/AccountProvider";
import { pick, type Computer } from "../account/picked";
import { holdLink, peekLink, poolVersion, releaseLink, subscribePool } from "../account/pool";
import { useAccountCall } from "../account/useAccountCall";
import type { Link } from "../lib/link";
import type { InboxSession, LinkState } from "../lib/model";
import type { Show } from "../lib/listPrefs";
import { connecting, narrow, noneLine, shown, stateGroups, type StateGroup } from "../lib/sessions";
import { asRow, folded, type Swarm } from "../lib/swarm";
import { openSession } from "../lib/start";
import { useTheme } from "../theme";
import { Button, Empty, Failed, Loading, Text } from "../ui";
import { askComputers, seen } from "./Computers";
import { PageHead } from "./PageHead";
import { SearchField } from "./SearchField";
import { ListFilters } from "./ListFilters";
import { DoneRow, GroupHead, RowGap, SessionRow } from "./SessionList";

/** A computer of the account, with its link's state when one is up. */
export interface Place {
  computer: Computer;
  state: LinkState | null;
}

/** A session, and the computer it is on. */
export interface Found {
  s: InboxSession;
  computer: Computer;
  /** The workers folded under it, when it leads a swarm. */
  swarm?: Swarm;
}

/**
 * Every online computer's sessions as one list, newest first, and what the
 * other computers say instead: when one was last seen, or that it has no
 * sessions yet. A search leaves those lines out.
 */
export function allRows(places: Place[], query = "") {
  const rows: Found[] = [];
  const notes: { computer: Computer; line: string }[] = [];
  for (const { computer, state } of places) {
    // Not online: no link, so nothing to search.
    if (!state) continue;
    // A search finds a worker too, on a row of its own. Without one it is under its captain's row.
    const { rows: own, swarms } = query.trim() ? { rows: shown(state.inbox, query), swarms: undefined } : folded(state.inbox);
    for (const s of own) rows.push({ s, computer, swarm: swarms?.get(s.id) });
    if (!state.inbox.length) notes.push({ computer, line: state.connected ? "No sessions yet" : connecting({ pcOffline: state.pcOffline, host: state.host }, computer.name) });
  }
  // The ones not online, with nothing to show but when they were seen, go last.
  for (const { computer, state } of places) if (!state) notes.push({ computer, line: seen(computer) });
  rows.sort((a, b) => (b.s.updated ?? 0) - (a.s.updated ?? 0));
  return { rows, notes: query.trim() ? [] : notes };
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
  const [allDone, setAllDone] = useState(false);
  // Which computer, and which sessions of it: for this visit only.
  const [scope, setScope] = useState("");
  const [show, setShow] = useState<Show>("all");

  // Its computer becomes the one picked, so the session screen and Back find it.
  const open = (computer: Computer, id: string) => {
    const link = links.get(computer.label);
    if (!link) return;
    pick(computer);
    openSession(link, id);
    router.push({ pathname: "/s/[session]", params: { session: id } });
  };

  const searching = !!query.trim();
  const { sections, older, notes, filters } = useMemo(() => {
    const { rows, notes } = allRows(places, query);
    // A captain counts in its swarm's state.
    const filters = narrow(rows, (r) => ({ name: r.computer.name, s: asRow(r.s, r.swarm) }), scope, show);
    // A search looks through every computer, whatever the filters say.
    const groups = stateGroups(searching ? rows : filters.rows, (r) => asRow(r.s, r.swarm), { all: searching || allDone });
    return { ...named(groups), notes: filters.scope || show !== "all" ? [] : notes, filters };
  }, [places, query, searching, allDone, scope, show]);
  const narrowed = show !== "all" || filters.scope ? noneLine(show, show === "needs" ? "" : filters.scope) : "";

  let empty;
  if (answer.k === "loading") empty = <Loading what="Reading your computers" />;
  else if (answer.k === "failed") empty = <Failed title="Your computers didn't load" why={answer.why} onRetry={retry} />;
  else if (answer.k === "blocked") empty = <Failed title="This account can't use the relay" why={answer.why} />;
  else if (!places.length) empty = <Empty title="No computers yet" hint="Sign in to Arakun on your computer. Signed in already? Turn on its Phone tab." icon="computer" />;
  else if (searching) empty = <Empty icon="search01" title={`No sessions match “${query.trim()}”`} />;
  else if (narrowed)
    empty = (
      <Empty
        icon="filter"
        title={narrowed}
        action={{
          label: "Clear filters",
          onPress: () => {
            setScope("");
            setShow("all");
          },
        }}
      />
    );

  const mutedOn = (r: Found) => (links.get(r.computer.label)?.getState().me?.muted ?? []).includes(r.s.id);
  return (
    <SafeAreaView edges={["top"]} style={styles.page}>
      <PageHead title="All computers" />
      {list?.length ? <SearchField value={query} onChange={setQuery} /> : null}
      {!searching && (filters.counts.all || narrowed) ? (
        <ListFilters title="Computers" every="All computers" scopes={filters.scopes} scope={filters.scope} onScope={setScope} states={{ show, counts: filters.counts, onShow: setShow }} />
      ) : null}
      {/* Draws only the rows near the screen: several computers can hold hundreds. */}
      <SectionList
        sections={sections}
        keyExtractor={(r) => `${r.computer.label}/${r.s.id}`}
        renderSectionHeader={({ section }) => <GroupHead group={section} />}
        renderItem={({ item, section }) => {
          const Row = section.flat ? DoneRow : SessionRow;
          return <Row s={item.s} muted={mutedOn(item)} where={item.computer.name} onOpen={() => open(item.computer, item.s.id)} swarm={item.swarm} />;
        }}
        ItemSeparatorComponent={RowGap}
        ListEmptyComponent={notes.length ? undefined : empty}
        ListFooterComponent={
          <>
            {older || allDone ? <Button label={allDone ? "Show fewer" : `Show ${older} older`} kind="ghost" small onPress={() => setAllDone(!allDone)} /> : null}
            {notes.map(({ computer, line }) => (
              <View key={computer.label} style={styles.note}>
                <GroupHead group={{ name: computer.name }} />
                <Text variant="callout" tone="textSubtle" style={{ paddingHorizontal: theme.space.xxs }}>
                  {line}
                </Text>
              </View>
            ))}
          </>
        }
        ListFooterComponentStyle={{ alignItems: "flex-start", paddingTop: theme.space.lg }}
        stickySectionHeadersEnabled={false}
        keyboardShouldPersistTaps="handled"
        keyboardDismissMode="on-drag"
        contentContainerStyle={[styles.grow, { paddingHorizontal: theme.space.xl, paddingBottom: theme.space.xxxl }]}
      />
    </SafeAreaView>
  );
}

// Typed for the list: a section's rows are `data`.
const named = <T,>(g: { groups: StateGroup<T>[]; older: number }) => ({ sections: g.groups, older: g.older });

const styles = StyleSheet.create({
  page: { flex: 1 },
  note: { alignSelf: "stretch" },
  grow: { flexGrow: 1 },
});
