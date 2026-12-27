// One secret of the keychain: a new one, or the one named in the address. Its
// value is never shown again once it is saved. The page in a browser has
// SecretForm.web.tsx.
import { useLocalSearchParams, useRouter } from "expo-router";
import { useState } from "react";
import { View } from "react-native";

import { type PhoneKeychain, useKeychainReads, useKeychainView, usePhoneKeychain } from "../../account/keychain";
import { type Entry, hostsTyped, MAX_NAME } from "../../lib/keychain/contents";
import { newId } from "../../lib/keychain/crypto";
import { known, type Known } from "../../lib/keychain/known";
import { useTheme } from "../../theme";
import { ask, Button, Empty, Fold, Group, Loading, Row, Text, Toggle, toast } from "../../ui";
import { Field } from "../CloudEnvironment";
import { Page, Problem, useEnvironments, useRun } from "./page";

export function SecretScreen() {
  const { id } = useLocalSearchParams<{ id?: string }>();
  const keychain = usePhoneKeychain();
  const { state } = useKeychainView(keychain);
  useKeychainReads(keychain, 15_000);
  const entry = state?.k === "open" ? state.contents.secrets.find((s) => s.id === id) : undefined;
  // Kept while it is edited: another device may delete it meanwhile, and saving then brings it back.
  const [opened, setOpened] = useState<Entry>();
  if (entry && !opened) setOpened(entry);
  let body;
  if (!keychain || (state && state.k !== "open")) body = <Empty title="This phone cannot open your keychain" hint="Go to Settings › Keychain to let it in." icon="square-lock02" />;
  else if (!state) body = <Loading what="Reading your keychain" />;
  else if (id && !opened) body = <Empty title="No such secret" hint="Another device may have deleted it." icon="square-lock02" />;
  else body = <Form keychain={keychain} entry={opened} />;
  return <Page title={opened ? `Edit ${opened.name}` : id ? "Secret" : "Add a secret"}>{body}</Page>;
}

function Form({ keychain, entry }: { keychain: PhoneKeychain; entry?: Entry }) {
  const theme = useTheme();
  const router = useRouter();
  const environments = useEnvironments();
  const { busy, failed, run } = useRun(false);
  const [id] = useState(() => entry?.id ?? newId());
  const [value, setValue] = useState("");
  const [name, setName] = useState(entry?.name ?? "");
  const [hosts, setHosts] = useState(entry?.hosts.join(", ") ?? "");
  const [variable, setVariable] = useState(entry?.variable ?? "");
  const [computers, setComputers] = useState(entry?.computers ?? true);
  const [every, setEvery] = useState(entry?.cloud === "every");
  const [only, setOnly] = useState<string[]>(entry && entry.cloud !== "every" ? entry.cloud.only : []);
  const [filled, setFilled] = useState<Known | null>(null);
  // Only a cloud environment is held to the hosts and has the variable.
  const clouds = every || only.length > 0;

  // A key Arakun knows fills in what is empty, or what the last one filled in.
  const typed = (text: string) => {
    setValue(text);
    const k = known(text);
    if (!k || k === filled) return;
    const free = (now: string, was?: string) => !now.trim() || now === was;
    if (free(name, filled?.name)) setName(k.name);
    if (free(hosts, filled?.hosts.join(", "))) setHosts(k.hosts.join(", "));
    if (free(variable, filled?.variable)) setVariable(k.variable);
    // With its hosts known, nothing is left to fill in for the cloud environments.
    if (!entry && !filled && !only.length) setEvery(true);
    setFilled(k);
  };
  const back = () => (router.canGoBack() ? router.back() : router.replace("/settings/keychain"));
  const save = async () => {
    let clash = false;
    // What is folded away is not saved; what the secret had stays.
    const at = clouds ? { variable, hosts: hostsTyped(hosts) } : { variable: entry?.variable ?? "", hosts: entry?.hosts ?? [] };
    const draft = { id, name, ...at, value: entry && !value.trim() ? null : value, cloud: every ? ("every" as const) : { only }, computers, was: entry?.changed ?? null };
    if (!(await run("save", async () => (clash = await keychain.change({ save: draft }))))) return;
    if (clash) toast(`Another device changed ${name.trim()} at the same time. What you saved replaced it.`);
    back();
  };
  const remove = () =>
    ask(`Delete ${entry!.name}?`, "Agents can no longer use it, on any device. The key itself keeps working at its service.", [
      { text: "Cancel", style: "cancel" },
      { text: "Delete", style: "destructive", onPress: () => void run("delete", () => keychain.change({ delete: id })).then((done) => done && back()) },
    ]);
  const field = (label: string, hint: string, input: React.ReactNode) => (
    <View style={{ gap: theme.space.sm }}>
      <Text variant="bodyStrong">{label}</Text>
      {input}
      {hint ? (
        <Text variant="callout" tone="textSubtle">
          {hint}
        </Text>
      ) : null}
    </View>
  );
  const editable = !busy;

  return (
    <>
      {field(
        "Value",
        entry ? "Leave it empty to keep the value it has. Arakun never shows it again." : "Known keys, such as Anthropic's and Stripe's, fill in the rest.",
        <Field label="Value" placeholder="Paste the key or token" value={value} onChange={typed} secret editable={editable} />,
      )}
      {field("Name", "", <Field label="Name" placeholder="Stripe test key" value={name} onChange={setName} maxLength={MAX_NAME} editable={editable} />)}
      <Group label="Where it works">
        <Toggle title="Your computers" detail="Agents ask once in each project. Commands there can read it." on={computers} onChange={setComputers} disabled={!editable} />
        <Toggle title="Every cloud environment" detail="Also the ones you make later. Agents there cannot read it." on={every} onChange={setEvery} disabled={!editable} />
        {every
          ? null
          : environments.map((m) => (
              <Toggle key={m.label} title={m.name} on={only.includes(m.label)} onChange={(on) => setOnly(on ? [...only, m.label] : only.filter((l) => l !== m.label))} disabled={!editable} />
            ))}
      </Group>
      <Fold open={clouds} gap={theme.space.xxl}>
        {field(
          "Works at these hosts",
          "Cloud environments send it nowhere else. Separate hosts with a comma. *.example.com covers every name under it.",
          <Field label="Works at these hosts" placeholder="api.stripe.com" value={hosts} onChange={setHosts} inputMode="url" editable={editable} />,
        )}
        {field(
          "Variable",
          "Agents in cloud environments find it in this environment variable.",
          <Field label="Variable" placeholder="STRIPE_API_KEY" value={variable} onChange={setVariable} autoCapitalize="characters" editable={editable} />,
        )}
        <Text variant="callout" tone="textSubtle">
          An agent can do anything this key allows at these hosts. Use one with few permissions.
        </Text>
      </Fold>
      <Problem why={failed} />
      <Button label={busy === "save" ? "Saving…" : "Save"} busy={busy === "save"} disabled={!!busy} onPress={() => void save()} />
      {entry ? (
        <Group>
          <Row title={busy === "delete" ? "Deleting…" : "Delete…"} danger disabled={!!busy} onPress={remove} />
        </Group>
      ) : null}
    </>
  );
}
