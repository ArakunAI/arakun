// The full New session form, for the agent's model and reasoning before the
// first message. The + reaches it through More options.

import { useRouter } from "expo-router";
import { useState } from "react";
import { ScrollView, StyleSheet, TextInput, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import { useLink } from "../lib/link";
import { formAt, lastPlace, placeLabel, useStartForm, type StartForm } from "../lib/places";
import { textStyles, useTheme } from "../theme";
import { Button, Group, IconButton, Loading, Row, Text } from "../ui";
import { carriedForm, Choices, useReplaceOnStarted } from "./start";

function Form({ init }: { init: StartForm }) {
  const theme = useTheme();
  const places = useLink((s) => s.places);
  const { form, options, agents, sent, waking, canSend, setPlace, setAgent, setText, pick, start } = useStartForm(init);
  useReplaceOnStarted();
  return (
    <View style={{ gap: theme.space.xxl }}>
      <Group label="Project">
        {places.map((p) => (
          <Row key={p.path} title={placeLabel(p)} selected={p.path === form.path} onPress={() => setPlace(p.path)} />
        ))}
      </Group>
      <Group label="Agent">
        {agents.map(([key, label]) => (
          <Row key={key} title={label} selected={form.agent === key} onPress={() => setAgent(key)} />
        ))}
      </Group>
      {options ? options.map((set) => <Choices key={set.key} set={set} picked={form.picked[set.key]} onPick={pick} />) : <Loading what="Reading models" />}
      <View style={{ gap: theme.space.md }}>
        <Text variant="eyebrow" style={{ paddingHorizontal: theme.space.xs }}>
          First message
        </Text>
        <TextInput
          accessibilityLabel="First message"
          placeholder="What should the agent do?"
          placeholderTextColor={theme.color.textFaint}
          value={form.text}
          onChangeText={setText}
          multiline
          autoFocus
          textAlignVertical="top"
          style={[
            textStyles.body,
            styles.field,
            {
              color: theme.color.text,
              backgroundColor: theme.color.raised,
              borderColor: theme.color.borderSubtle,
              borderRadius: theme.radius.lg,
              padding: theme.space.lg,
              minHeight: theme.size.touch * 3,
            },
          ]}
        />
      </View>
      <Button label={waking ? "Waking…" : sent ? "Starting…" : "Start session"} disabled={!canSend} onPress={start} />
    </View>
  );
}

export function NewSession() {
  const theme = useTheme();
  const router = useRouter();
  const host = useLink((s) => s.host);
  const places = useLink((s) => s.places);
  // The quick sheet's form when it led here, else the place used last. Opened
  // before the computer listed its places, it waits for them. Taken once:
  // later lists leave the form alone.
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
      <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={{ padding: theme.space.xl, paddingBottom: theme.space.xxxl }}>
        {init ? <Form init={init} /> : <Loading what="Reading projects" />}
      </ScrollView>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  page: { flex: 1 },
  head: { flexDirection: "row", alignItems: "center" },
  grow: { flex: 1, minWidth: 0 },
  field: { borderWidth: StyleSheet.hairlineWidth },
});
