// The full New session form: the first message, then where it runs and who
// runs it, each setting one row that opens its choices. The + reaches it
// through More options.

import { useRouter } from "expo-router";
import { useContext, useRef, useState, type ComponentRef } from "react";
import { KeyboardAvoidingView, Platform, ScrollView, StyleSheet, View } from "react-native";
import { SafeAreaView, useSafeAreaInsets } from "react-native-safe-area-context";

import { LinkContext, useLink } from "../lib/link";
import { offlineLine, offlineSince } from "../lib/offline";
import { agentName, branchOf, currentSetting, formAt, lastPlace, placeFor, useStartForm, type StartForm } from "../lib/places";
import type { Shot } from "../lib/shots";
import { useTheme } from "../theme";
import { Button, Chip, Group, IconButton, Loading, OfflineBanner, Row, Sheet, Text } from "../ui";
import { useSide } from "./pane";
import { MOST_SHOTS, pickShots } from "./session/pickShots";
import { usePictures } from "./session/pictures";
import { EnterHint, ShotChips } from "./session/Composer";
import { carriedForm, Choices, FirstMessage, useReplaceOnStarted } from "./start";

// Which setting's choices show in the sheet: the project, the branch, the
// agent, or one of the settings the agent offers, by its key.
// In the pane the agent and all it offers are one chip, and one sheet.
type Open = null | { kind: "project" } | { kind: "branch" } | { kind: "agent" } | { kind: "setting"; key: string };

function Form({ init }: { init: StartForm }) {
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const places = useLink((s) => s.places);
  const side = useSide();
  const connected = useLink((s) => s.connected);
  const { form, options, agents, sent, canSend, shots, setShots, setPlace, setAgent, setText, pick, start } = useStartForm(init, { needLink: side });
  const [open, setOpen] = useState<Open>(null);
  const box = useRef<ComponentRef<typeof View>>(null);
  const addShots = (more: Shot[]) => setShots((had) => [...had, ...more].slice(0, MOST_SHOTS));
  const [writing, setWriting] = useState(false);
  const dropping = usePictures({ area: box, room: MOST_SHOTS - shots.length, add: addShots });
  useReplaceOnStarted();
  const close = () => setOpen(null);

  const place = places.find((p) => p.path === form.path);
  const projects = [...new Set(places.map((p) => p.project))];
  const branches = place ? places.filter((p) => p.project === place.project) : [];
  const setting = open?.kind === "setting" ? options?.find((s) => s.key === open.key) : undefined;

  let title = "";
  let choices = null;
  if (open?.kind === "project") {
    title = "Project";
    choices = (
      <Group>
        {projects.map((name) => (
          <Row
            key={name}
            title={name}
            selected={name === place?.project}
            onPress={() => {
              // The project's place used last, or its first.
              const p = placeFor(places, name);
              if (p && name !== place?.project) setPlace(p.path);
              close();
            }}
          />
        ))}
      </Group>
    );
  } else if (open?.kind === "branch") {
    title = "Branch";
    choices = (
      <Group>
        {branches.map((p) => (
          <Row
            key={p.path}
            title={branchOf(p)}
            selected={p.path === form.path}
            onPress={() => {
              setPlace(p.path);
              close();
            }}
          />
        ))}
      </Group>
    );
  } else if (open?.kind === "agent") {
    title = "Agent";
    choices = (
      <Group>
        {agents.map(([key, label]) => (
          <Row
            key={key}
            title={label}
            selected={form.agent === key}
            onPress={() => {
              setAgent(key);
              if (!side) close();
            }}
          />
        ))}
      </Group>
    );
    if (side)
      choices = (
        <>
          {choices}
          {options ? options.map((set) => <Choices key={set.key} set={set} picked={form.picked[set.key]} onPick={pick} />) : <Loading what="Reading models" />}
        </>
      );
  } else if (setting) {
    title = setting.label;
    choices = (
      <Choices
        bare
        set={setting}
        picked={form.picked[setting.key]}
        onPick={(key, id) => {
          pick(key, id);
          close();
        }}
      />
    );
  }

  const sheet = (
    <Sheet open={open !== null && choices !== null} title={title} onClose={close}>
      {choices}
    </Sheet>
  );

  if (side) {
    const offered = ["modelId", "reasoningEffort"].map((k) => currentSetting(options, form.picked, k));
    return (
      <View style={{ gap: theme.space.lg }}>
        <View ref={box} style={[styles.box, { backgroundColor: theme.color.raised, borderColor: dropping || (writing && Platform.OS === "web") ? theme.color.accent : theme.color.border, borderRadius: theme.radius.xl }]}>
          <FirstMessage bare agent={form.agent} value={form.text} onChange={setText} onStart={start} onWriting={setWriting} lines={2} />
          {shots.length ? <ShotChips shots={shots} onRemove={(i) => setShots((had) => had.filter((_, j) => j !== i))} /> : null}
          <View style={[styles.head, styles.ends, { padding: theme.space.md }]}>
            <IconButton icon="image-add01" label="Add photos" disabled={shots.length >= MOST_SHOTS} onPress={() => void pickShots(MOST_SHOTS - shots.length).then(addShots)} />
            <View style={[styles.head, { gap: theme.space.md }]}>
              <EnterHint>Enter starts</EnterHint>
              <IconButton primary icon="arrow-up02" label="Start session" disabled={!canSend || !connected} onPress={start} />
            </View>
          </View>
        </View>
        <View style={[styles.chips, { gap: theme.space.md }]}>
          <Chip name="Project" label={place?.project ?? ""} open={open?.kind === "project"} onPress={projects.length > 1 ? () => setOpen({ kind: "project" }) : undefined} />
          <Chip name="Branch" label={place ? branchOf(place) : ""} open={open?.kind === "branch"} onPress={branches.length > 1 ? () => setOpen({ kind: "branch" }) : undefined} />
          <Chip name="Agent" label={agentName(form.agent)} detail={offered.filter(Boolean).join(" · ")} open={open?.kind === "agent"} onPress={() => setOpen({ kind: "agent" })} />
        </View>
        {sheet}
      </View>
    );
  }

  return (
    <>
      <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={{ padding: theme.space.xl, gap: theme.space.xxl }}>
        <FirstMessage agent={form.agent} value={form.text} onChange={setText} onStart={start} lines={3} />
        <Group label="Where">
          <Row title="Project" value={place?.project ?? ""} chevron={projects.length > 1} onPress={projects.length > 1 ? () => setOpen({ kind: "project" }) : undefined} />
          <Row title="Branch" value={place ? branchOf(place) : ""} chevron={branches.length > 1} onPress={branches.length > 1 ? () => setOpen({ kind: "branch" }) : undefined} />
        </Group>
        <Group label="Who">
          <Row title="Agent" value={agentName(form.agent)} chevron onPress={() => setOpen({ kind: "agent" })} />
          {options ? (
            options.map((set) => (
              <Row key={set.key} title={set.label} value={currentSetting(options, form.picked, set.key) ?? ""} chevron onPress={() => setOpen({ kind: "setting", key: set.key })} />
            ))
          ) : (
            // The agent has not said what it offers yet; a start now takes its defaults.
            <Loading what="Reading models" />
          )}
        </Group>
      </ScrollView>
      {/* At the bottom edge, above the keyboard: not at the end of the scroll. */}
      <View style={{ paddingHorizontal: theme.space.xl, paddingTop: theme.space.md, paddingBottom: Math.max(insets.bottom, theme.space.xl) }}>
        <Button label={sent ? "Starting…" : "Start session"} disabled={!canSend} onPress={start} />
      </View>
      {sheet}
    </>
  );
}

/** The banner while the computer is away: nothing starts until it is back. */
function Away() {
  const link = useContext(LinkContext);
  const connected = useLink((s) => s.connected);
  const host = useLink((s) => s.host);
  const pcOffline = useLink((s) => s.pcOffline);
  const waking = useLink((s) => s.waking);
  const wakeRefused = useLink((s) => s.wakeRefused);
  const since = offlineSince(link, connected);
  return <OfflineBanner line={connected ? "" : offlineLine({ pcOffline, host, waking, wakeRefused }, since)} />;
}

export function NewSession() {
  const theme = useTheme();
  const router = useRouter();
  const side = useSide();
  const host = useLink((s) => s.host);
  const places = useLink((s) => s.places);
  const [init, setInit] = useState<StartForm | null>(null);
  if (!init && places.length) {
    const handed = carriedForm();
    const p = lastPlace(places);
    const next = handed && places.some((x) => x.path === handed.path) ? handed : p ? formAt(p) : null;
    if (next) setInit(next);
  }
  const back = () => (router.canGoBack() ? router.back() : router.replace("/"));
  // Next to the sidebar it is what the pane shows with no session open: the
  // message in the middle, and nothing to go back to.
  if (side)
    return (
      <SafeAreaView edges={["top"]} style={styles.page}>
        <Away />
        <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={[styles.middle, { padding: theme.space.xl, gap: theme.space.lg }]}>
          <Text variant="title" accessibilityRole="header">
            New session
          </Text>
          {init ? <Form init={init} /> : <Loading what="Reading projects" />}
        </ScrollView>
      </SafeAreaView>
    );
  return (
    <SafeAreaView edges={["top"]} style={styles.page}>
      <KeyboardAvoidingView style={styles.page} behavior={Platform.OS === "ios" ? "padding" : undefined}>
        <View style={[styles.head, { gap: theme.space.md, paddingHorizontal: theme.space.xl, paddingVertical: theme.space.md }]}>
          <IconButton icon="arrow-left01" label="Back" onPress={back} />
          <View style={styles.grow}>
            <Text variant="title" accessibilityRole="header">
              New session
            </Text>
            {host ? (
              <Text variant="callout" tone="textSubtle">
                {host}
              </Text>
            ) : null}
          </View>
        </View>
        {init ? (
          <Form init={init} />
        ) : (
          <View style={{ padding: theme.space.xl }}>
            <Loading what="Reading projects" />
          </View>
        )}
      </KeyboardAvoidingView>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  page: { flex: 1 },
  head: { flexDirection: "row", alignItems: "center" },
  grow: { flex: 1, minWidth: 0 },
  box: { borderWidth: StyleSheet.hairlineWidth },
  ends: { justifyContent: "space-between" },
  chips: { flexDirection: "row", flexWrap: "wrap" },
  middle: { flexGrow: 1, justifyContent: "center" },
});
