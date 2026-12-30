// A cloud environment's own screen, opened from Computers: a preview of a web
// server that runs there, its checkpoints, the hosts it may reach, its size, how
// long one task may run, and Wake, Stop and Remove. What the service has no route for
// has no row.
import { useLocalSearchParams, useRouter } from "expo-router";
import { useCallback, useState, type ReactNode } from "react";
import { ScrollView, StyleSheet, TextInput } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";

import type { AccountClient, SessionToken } from "../account/client";
import { usePhoneKeychain } from "../account/keychain";
import { pick, pickedComputer } from "../account/picked";
import { useAccountCall, type Answer } from "../account/useAccountCall";
import { type CloudMachine, cloudRemoveQuestion, diskLine, hostsLine, kept, limitLabel, machineLine, NO_LIMIT_TEXT, previewPort, RUN_LIMITS, SIZES, sizeLater, sizeLine, sizeName } from "../lib/cloud";
import { textStyles, useTheme } from "../theme";
import { ask, Button, Empty, Failed, Group, Loading, Row, Sheet, Text } from "../ui";
import { type Cloud, useCloud, useCloudFlag, useOnCloudChange } from "./CloudGroup";
import { EnvironmentKeychain } from "./keychain/EnvironmentKeychain";
import { openLater } from "./openLater";
import { PageHead } from "./PageHead";

/** One read about the environment `label`, asked again after every change to a cloud environment. */
export function useAbout<T>(label: string, read: (c: AccountClient, t: SessionToken, label: string) => Promise<T>): { answer: Answer<T>; retry: () => void } {
  const call = useCallback((c: AccountClient, t: SessionToken) => read(c, t, label), [read, label]);
  const { answer, retry, refresh } = useAccountCall(call);
  useOnCloudChange(refresh);
  return { answer, retry };
}

export const readCheckpoints = (c: AccountClient, t: SessionToken, label: string) => c.cloudCheckpoints(t, label);
const readKeychain = (c: AccountClient, t: SessionToken, label: string) => c.cloudKeychain(t, label);
export const readHosts = (c: AccountClient, t: SessionToken, label: string) => c.cloudHosts(t, label);

/** A page about the environment in the address, once it is known; until then, or without one, why not. */
export function CloudPage({ title, children }: { title?: string; children: (m: CloudMachine, cloud: Cloud) => ReactNode }) {
  const theme = useTheme();
  const { label } = useLocalSearchParams<{ label: string }>();
  const flag = useCloudFlag();
  const cloud = useCloud(flag);
  const m = cloud.machines?.find((x) => x.label === label);
  let body;
  if (m) body = children(m, cloud);
  else if (flag === null || (flag && !cloud.read)) body = <Loading what="Reading your cloud environment" />;
  else if (flag && !cloud.machines) body = <Failed title="Your cloud environment didn't load" onRetry={cloud.refresh} />;
  else body = <Empty title="No such cloud environment" hint="It may have been removed." icon="server-stack01" />;
  return (
    <SafeAreaView edges={["top"]} style={styles.page}>
      <PageHead title={title ?? m?.name ?? "Cloud environment"} />
      <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={{ padding: theme.space.xl, gap: theme.space.xxl, paddingBottom: theme.space.xxxl }}>
        {body}
      </ScrollView>
    </SafeAreaView>
  );
}

/** One line to type in, as on every page of a cloud environment. `secret` hides it and keeps it from what fills in passwords. */
export function Field({ label, placeholder, value, onChange, onSubmit, secret, ...rest }: {
  label: string;
  placeholder?: string;
  value: string;
  onChange: (text: string) => void;
  onSubmit?: () => void;
  inputMode?: "numeric" | "url";
  autoCapitalize?: "none" | "characters";
  maxLength?: number;
  editable?: boolean;
  secret?: boolean;
}) {
  const theme = useTheme();
  return (
    <TextInput
      accessibilityLabel={label}
      placeholder={placeholder}
      placeholderTextColor={theme.color.textFaint}
      value={value}
      onChangeText={onChange}
      onSubmitEditing={onSubmit}
      autoCorrect={false}
      autoCapitalize={rest.inputMode ? "none" : "sentences"}
      {...(secret ? { secureTextEntry: true, spellCheck: false, autoCapitalize: "none", autoComplete: "off", importantForAutofill: "no" } : null)}
      {...rest}
      style={[
        textStyles.body,
        styles.field,
        { color: theme.color.text, borderColor: theme.color.border, borderRadius: theme.radius.md, padding: theme.space.md, minHeight: theme.size.touch },
      ]}
    />
  );
}

export function CloudEnvironment() {
  return <CloudPage>{(m, cloud) => <Environment m={m} cloud={cloud} />}</CloudPage>;
}

function Environment({ m, cloud }: { m: CloudMachine; cloud: Cloud }) {
  const router = useRouter();
  const keychain = usePhoneKeychain();
  const [busy, setBusy] = useState<"" | "wake" | "sleep" | "remove">("");
  const [sheet, setSheet] = useState<"" | "preview" | "size" | "sleep">("");
  const [port, setPort] = useState("5173");
  const checkpoints = useAbout(m.label, readCheckpoints).answer;
  const hosts = useAbout(m.label, readHosts).answer;
  const secrets = useAbout(m.label, readKeychain).answer;

  const run = async (action: "wake" | "sleep" | "remove") => {
    setBusy(action);
    const done = await cloud.act((c, t) => c.cloudAction(t, m.label, action));
    setBusy("");
    if (!done || action !== "remove") return;
    void keychain?.environment(m.label, false);
    if (pickedComputer()?.label === m.label) pick(null);
    if (router.canGoBack()) router.back();
    else router.replace("/computers");
  };
  const remove = () =>
    ask(cloudRemoveQuestion(m.name), undefined, [
      { text: "Cancel", style: "cancel" },
      { text: "Remove", style: "destructive", onPress: () => void run("remove") },
    ]);
  // A stop the operator or the allowance made is lifted only there: waking would be refused.
  const canWake = !m.running && (m.stopped === null || m.stopped === "task_cap");
  const limit = m.run_limit_minutes;
  const close = () => setSheet("");

  return (
    <>
      <Group>
        <Row icon="server-stack01" title={machineLine(m, cloud.usage)} detail={diskLine(m) ?? undefined} />
      </Group>
      <Group>
        <Row
          icon="globe"
          title="Open a preview"
          detail={m.running ? "A web server that runs here" : "Wake it to open a server that runs here."}
          chevron
          disabled={!m.running}
          onPress={() => setSheet("preview")}
        />
        {about(checkpoints, "Checkpoints", "git-commit", (v) => `${kept(v)} of ${v.max}`, () => router.push({ pathname: "/computers/[label]/checkpoints", params: { label: m.label } }))}
        {about(hosts, "Network", "internet", hostsLine, () => router.push({ pathname: "/computers/[label]/network", params: { label: m.label } }))}
        {m.size ? <Row icon="gauge" title="Size" value={sizeName(m.size)} chevron onPress={() => setSheet("size")} /> : null}
        {limit === undefined ? null : <Row icon="clock01" title="Sleep after" value={limitLabel(limit)} chevron onPress={() => setSheet("sleep")} />}
      </Group>
      <EnvironmentKeychain m={m} has={secrets.k === "done" ? secrets.value : null} />
      <Group>
        {m.running ? (
          <Row title={busy === "sleep" ? "Stopping…" : "Stop"} disabled={!!busy} onPress={() => void run("sleep")} />
        ) : canWake ? (
          <Row title={busy === "wake" ? "Waking…" : "Wake"} disabled={!!busy} onPress={() => void run("wake")} />
        ) : null}
        <Row title={busy === "remove" ? "Removing…" : "Remove"} danger disabled={!!busy} onPress={remove} />
      </Group>
      <Sheet open={sheet === "preview"} title="Open a preview" onClose={close}>
        <Preview m={m} cloud={cloud} port={port} setPort={setPort} close={close} />
      </Sheet>
      <Sheet open={sheet === "size"} title="Size" onClose={close}>
        <Size m={m} cloud={cloud} close={close} />
      </Sheet>
      <Sheet open={sheet === "sleep"} title="Sleep after" onClose={close}>
        <RunLimit m={m} cloud={cloud} close={close} />
      </Sheet>
    </>
  );
}

/** The row to a page about the environment, with what it says now. None from a service that has no such page. */
function about<T>(answer: Answer<T | null>, title: string, icon: "git-commit" | "internet", line: (v: T) => string, open: () => void) {
  if (answer.k === "done" && answer.value === null) return null;
  const value = answer.k === "done" ? line(answer.value as T) : undefined;
  return <Row icon={icon} title={title} value={value} chevron onPress={open} />;
}

function Preview({ m, cloud, port, setPort, close }: { m: CloudMachine; cloud: Cloud; port: string; setPort: (p: string) => void; close: () => void }) {
  const [busy, setBusy] = useState(false);
  const number = previewPort(port);
  const open = async () => {
    if (!number || busy) return;
    setBusy(true);
    await openLater(async () => {
      let url = null as string | null;
      await cloud.act(async (c, t) => {
        url = await c.cloudPreview(t, m.label, number);
      });
      return url;
    });
    setBusy(false);
    close();
  };
  return (
    <>
      <Text variant="callout" tone="textMuted">
        Port
      </Text>
      <Field label="Port" value={port} onChange={setPort} onSubmit={() => void open()} inputMode="numeric" maxLength={5} editable={!busy} />
      <Text variant="callout" tone="textSubtle">
        Only you can open it. The server must listen on 0.0.0.0.
      </Text>
      <Button label={busy ? "Opening…" : "Open"} busy={busy} disabled={busy || !number} onPress={() => void open()} />
    </>
  );
}

/** What `m` runs on from its next wake, and the size it has now while that is another. */
function Size({ m, cloud, close }: { m: CloudMachine; cloud: Cloud; close: () => void }) {
  const [busy, setBusy] = useState(false);
  const later = sizeLater(m);
  const set = async (size: string) => {
    setBusy(true);
    const done = await cloud.act((c, t) => c.setCloudSize(t, m.label, size));
    setBusy(false);
    // Awake, it stays open: the line below the sizes says when the choice counts.
    if (done && !m.running) close();
  };
  return (
    <>
      <Group>
        {SIZES.map((s) => (
          <Row
            key={s.size}
            title={s.name}
            detail={sizeLine(s)}
            selected={s.size === m.size}
            disabled={busy}
            onPress={() => (s.size === m.size ? close() : void set(s.size))}
          />
        ))}
      </Group>
      {later ? (
        <Text variant="callout" tone="textSubtle">
          {later}
        </Text>
      ) : null}
    </>
  );
}

/** How long one task may run before `m` sleeps; the plan's default is marked until the owner chooses. */
function RunLimit({ m, cloud, close }: { m: CloudMachine; cloud: Cloud; close: () => void }) {
  const value = m.run_limit_minutes;
  const [busy, setBusy] = useState(false);
  if (value === undefined) return null;
  // A plan's default can be a length the owner cannot choose: it gets its own row while it holds.
  const choices = m.run_limit_default && !RUN_LIMITS.includes(value) ? [value, ...RUN_LIMITS] : RUN_LIMITS;
  const set = async (n: number | null) => {
    setBusy(true);
    const done = await cloud.act((c, t) => c.setRunLimit(t, m.label, n));
    setBusy(false);
    if (done) close();
  };
  return (
    <Group>
      {choices.map((n) => (
        <Row
          key={String(n)}
          title={`${limitLabel(n)}${n === value && m.run_limit_default ? " (plan default)" : ""}`}
          detail={n === null ? NO_LIMIT_TEXT : undefined}
          selected={n === value}
          disabled={busy}
          onPress={() => (n === value ? close() : void set(n))}
        />
      ))}
    </Group>
  );
}

const styles = StyleSheet.create({
  page: { flex: 1 },
  field: { borderWidth: StyleSheet.hairlineWidth },
});
