// The full New session form: the first message, then where it runs and who
// runs it, each setting one row that opens its choices. The + reaches it
// through More options.

import { useRouter } from "expo-router";
import { useState } from "react";
import { KeyboardAvoidingView, Platform, ScrollView, StyleSheet, View } from "react-native";
import { SafeAreaView, useSafeAreaInsets } from "react-native-safe-area-context";

import { useLink } from "../lib/link";
import { agentName, branchOf, currentSetting, formAt, lastPlace, placeFor, useStartForm, type StartForm } from "../lib/places";
import { useTheme } from "../theme";
import { Button, Group, IconButton, Loading, Row, Sheet, Text } from "../ui";
import { carriedForm, Choices, FirstMessage, useReplaceOnStarted } from "./start";

// Which setting's choices show in the sheet: the project, the branch, the
// agent, or one of the settings the agent offers, by its key.
type Open = null | { kind: "project" } | { kind: "branch" } | { kind: "agent" } | { kind: "setting"; key: string };

function Form({ init }: { init: StartForm }) {
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const places = useLink((s) => s.places);
  const { form, options, agents, sent, canSend, setPlace, setAgent, setText, pick, start } = useStartForm(init);
  const [open, setOpen] = useState<Open>(null);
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
              close();
            }}
          />
        ))}
      </Group>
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

  return (
    <>
      <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={{ padding: theme.space.xl, gap: theme.space.xxl }}>
        <FirstMessage agent={form.agent} value={form.text} onChange={setText} lines={3} />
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
      <Sheet open={open !== null && choices !== null} title={title} onClose={close}>
        {choices}
      </Sheet>
    </>
  );
}

export function NewSession() {
  const theme = useTheme();
  const router = useRouter();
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
});
