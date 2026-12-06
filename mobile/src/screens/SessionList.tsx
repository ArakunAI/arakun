// The home screen: one list of the computer's sessions, as docs/design.md
// "Navigation on mobile" has it. What needs you comes first, then the rest
// by project, with search above. The computer's name is the title.

import { useRouter } from "expo-router";
import { useContext, useState } from "react";
import { Pressable, ScrollView, StyleSheet, TextInput, View } from "react-native";
import { SafeAreaView, useSafeAreaInsets } from "react-native-safe-area-context";

import { agoText, clock } from "../lib/format";
import { LinkContext, useLink } from "../lib/link";
import type { InboxSession } from "../lib/model";
import { useMuted } from "../lib/mute";
import { offlineLine, offlineSince } from "../lib/offline";
import { agentName } from "../lib/places";
import { asksLine, connecting, connectingHint, listGroups } from "../lib/sessions";
import { openSession } from "../lib/start";
import { textStyles, tokens, useTheme } from "../theme";
import { Empty, Failed, Icon, Loading, OfflineBanner, StatusMark, Text, type SessionState } from "../ui";
import { PlusButton } from "./PlusButton";

const STATE: Record<NonNullable<InboxSession["status"]>, SessionState> = {
  working: "working",
  needs_input: "needsYou",
  error: "failed",
  idle: "done",
};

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
      return ["Done", when].filter(Boolean).join(" · ");
  }
}

/** A session in the list: its mark and title, "Failed" when it failed, and its line. */
function SessionRow({ s, muted, onOpen }: { s: InboxSession; muted: boolean; onOpen: (id: string) => void }) {
  const theme = useTheme();
  const status = s.status ?? "idle";
  const title = s.title || "Untitled session";
  const line = rowLine(s);
  const failed = status === "error";
  const label = [title, failed ? "Failed" : "", muted ? "Muted" : "", line].filter(Boolean).join(", ");
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      onPress={() => onOpen(s.id)}
      style={({ pressed }) => [
        styles.row,
        {
          gap: theme.space.xxs,
          paddingVertical: theme.space.md,
          paddingHorizontal: theme.space.lg,
          minHeight: theme.size.touch,
          borderRadius: theme.radius.lg,
          backgroundColor: pressed ? theme.color.fillHover : theme.color.raised,
          // What needs you is the one row outlined in amber.
          borderColor: status === "needs_input" ? theme.color[tokens.status.needsYou] : theme.color.borderSubtle,
        },
      ]}
    >
      <View style={[styles.line, { gap: theme.space.md }]}>
        <View style={styles.mark}>
          <StatusMark state={STATE[status]} />
        </View>
        <Text variant="bodyStrong" numberOfLines={2} style={styles.grow}>
          {title}
        </Text>
        {muted ? <Icon name="notification-off01" size={12} tone="textFaint" /> : null}
        {failed ? (
          <Text variant="callout" tone="error">
            Failed
          </Text>
        ) : null}
      </View>
      <Text variant="callout" tone="textSubtle" numberOfLines={2}>
        {line}
      </Text>
    </Pressable>
  );
}

function Group({ name, needs, rows, muted, onOpen }: { name: string; needs?: boolean; rows: InboxSession[]; muted: string[]; onOpen: (id: string) => void }) {
  const theme = useTheme();
  return (
    <View testID={`group-${name}`} style={{ marginTop: theme.space.xl, gap: theme.space.sm }}>
      <Text variant="eyebrow" accessibilityRole="header" tone={needs ? "accentInk" : "textFaint"} style={{ paddingHorizontal: theme.space.xxs }}>
        {needs ? `${name} · ${rows.length}` : name}
      </Text>
      {rows.map((s) => (
        <SessionRow key={s.id} s={s} muted={muted.includes(s.id)} onOpen={onOpen} />
      ))}
    </View>
  );
}

/** What the list holds: the sessions, or why there are none. */
function Body({ query, onOpen }: { query: string; onOpen: (id: string) => void }) {
  const link = useContext(LinkContext);
  const inbox = useLink((s) => s.inbox);
  const connected = useLink((s) => s.connected);
  const host = useLink((s) => s.host);
  const pcOffline = useLink((s) => s.pcOffline);
  const muted = useMuted();
  // The computer names itself with its first list: till then nothing is known.
  const heard = !!host || inbox.length > 0;

  if (!heard) {
    if (pcOffline)
      return (
        <Failed
          title={`Couldn't reach ${host || "the computer"}`}
          why={`Arakun on it has been away since ${clock(pcOffline)}.`}
          onRetry={() => link?.retryNow()}
        />
      );
    return connected ? <Loading what="Reading sessions" /> : <Loading what={connecting({ pcOffline, host })} hint={connectingHint()} />;
  }
  if (!inbox.length) return <Empty title="No sessions yet" hint="Start one with +, or on the computer." />;

  const { needs, projects, loose, found } = listGroups(inbox, query);
  // What found nothing, with no button: the search box is the way out.
  if (!found) return <Empty icon="search01" title={`No sessions match “${query.trim()}”`} />;
  return (
    <>
      {needs.length ? <Group name="Needs you" needs rows={needs} muted={muted} onOpen={onOpen} /> : null}
      {projects.map((p) => (
        <Group key={p.name} name={p.name || "No project"} rows={p.rows} muted={muted} onOpen={onOpen} />
      ))}
      {loose.length ? <Group name="Other" rows={loose} muted={muted} onOpen={onOpen} /> : null}
    </>
  );
}

export function SessionList() {
  const theme = useTheme();
  const router = useRouter();
  const insets = useSafeAreaInsets();
  const link = useContext(LinkContext);
  const connected = useLink((s) => s.connected);
  const host = useLink((s) => s.host);
  const pcOffline = useLink((s) => s.pcOffline);
  const [query, setQuery] = useState("");
  const since = offlineSince(link, connected);
  const offline = connected ? "" : offlineLine({ pcOffline, host }, since);

  // Through the link first, so the session screen finds it open.
  const open = (id: string) => {
    if (link) openSession(link, id);
    router.push({ pathname: "/s/[session]", params: { session: id } });
  };

  const side = theme.space.xl;
  return (
    <SafeAreaView edges={["top"]} style={styles.page}>
      <OfflineBanner line={offline} />
      <View style={{ paddingHorizontal: side, paddingTop: theme.space.xs, paddingBottom: theme.space.md }}>
        <Text variant="largeTitle" accessibilityRole="header" numberOfLines={1}>
          {host || "Sessions"}
        </Text>
      </View>
      <View
        style={[
          styles.search,
          {
            marginHorizontal: side,
            marginBottom: theme.space.xs,
            paddingHorizontal: theme.space.lg + theme.space.xxs,
            gap: theme.space.md,
            minHeight: theme.size.touch,
            backgroundColor: theme.color.raised,
            borderColor: theme.color.borderSubtle,
            borderRadius: theme.radius.lg,
          },
        ]}
      >
        <Icon name="search01" tone="textFaint" />
        <TextInput
          accessibilityLabel="Search sessions"
          role="searchbox"
          placeholder="Search sessions"
          placeholderTextColor={theme.color.textFaint}
          value={query}
          onChangeText={setQuery}
          autoCapitalize="none"
          autoCorrect={false}
          inputMode="search"
          returnKeyType="search"
          clearButtonMode="while-editing"
          style={[textStyles.body, styles.grow, { color: theme.color.text }]}
        />
      </View>
      <ScrollView
        keyboardShouldPersistTaps="handled"
        keyboardDismissMode="on-drag"
        // The last row clears the +, which floats over the end of the list.
        contentContainerStyle={[styles.grow, { paddingHorizontal: side, paddingBottom: theme.space.xxxl * 3 }]}
      >
        <Body query={query} onOpen={open} />
      </ScrollView>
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
  // Level with the first line of the title.
  mark: { height: textStyles.bodyStrong.lineHeight, justifyContent: "center" },
  grow: { flexGrow: 1, flexShrink: 1, minWidth: 0 },
  fab: { position: "absolute" },
  search: { flexDirection: "row", alignItems: "center", borderWidth: StyleSheet.hairlineWidth },
});
