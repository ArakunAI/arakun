// The account's keychain on this phone, as Settings › Keychain has it on a
// computer: make one or get in, the secrets, the approved devices, and the
// recovery code. The page in a browser has Keychain.web.tsx.
import * as Clipboard from "expo-clipboard";
import { useRouter } from "expo-router";
import { useCallback, useState } from "react";
import { View } from "react-native";

import { type PhoneKeychain, useKeychainReads, useKeychainView, usePhoneKeychain, type View as KeychainView } from "../../account/keychain";
import type { Approved } from "../../lib/keychain/contents";
import type { Asking, State } from "../../lib/keychain/keychain";
import { useTheme } from "../../theme";
import { ask, Button, Empty, Failed, Group, Loading, OfflineBanner, Row, Sheet, Text, Toggle, toast } from "../../ui";
import { Field } from "../CloudEnvironment";
import { SearchField } from "../SearchField";
import { Page, Problem, Said, Signs, useEnvironments, useRun } from "./page";
import { found, onDay, worksIn } from "./words";

/** From this many secrets the page has a search box. */
const SEARCH_FROM = 10;

export function KeychainScreen() {
  const keychain = usePhoneKeychain();
  const view = useKeychainView(keychain);
  // While someone holds two devices side by side, the other one's answer shows soon.
  useKeychainReads(keychain, view.state?.k === "waiting" ? 3_000 : 15_000);
  return <Page title="Keychain">{keychain ? <Body keychain={keychain} view={view} /> : <Empty title="Sign in to use a keychain" hint="The keychain belongs to your Arakun account." icon="square-lock02" />}</Page>;
}

function Body({ keychain, view }: { keychain: PhoneKeychain; view: KeychainView }) {
  const { state, error, code } = view;
  if (code) return <NewCode keychain={keychain} code={code.code} removed={code.removed} />;
  if (!state) return error ? <Failed title="Could not read your keychain" why={error} onRetry={() => void keychain.refresh()} /> : <Loading what="Reading your keychain" />;
  return (
    <>
      {error ? <OfflineBanner line="Could not read your keychain" note={error} /> : null}
      {state.k === "none" ? <None keychain={keychain} deleted={state.deleted} /> : null}
      {state.k === "outside" || state.k === "waiting" ? <Outside keychain={keychain} state={state} /> : null}
      {state.k === "open" ? <Open keychain={keychain} state={state} /> : null}
    </>
  );
}

function None({ keychain, deleted }: { keychain: PhoneKeychain; deleted: boolean }) {
  const { busy, run } = useRun(true);
  return (
    <Said
      title="No keychain yet"
      lines={[
        ...(deleted ? ["Another device deleted your keychain. You can make a new one."] : []),
        "Save an API key once. Your agents can use it on your computers and in cloud environments.",
        "It is encrypted on this phone before it leaves.",
      ]}
    >
      <Button label={busy ? "Making it…" : "Make a keychain"} busy={!!busy} onPress={() => void run("make", keychain.make)} />
    </Said>
  );
}

const WHY = {
  new: "Your account has a keychain. Ask a device that can open it, or use the recovery code.",
  removed: "Another device removed this one. Ask to join again, or use the recovery code.",
  replaced: "Your keychain was deleted and made again. Ask a device that can open the new one, or use its recovery code.",
  unknown: "Your keychain has a new key from a device this phone does not know. Ask to join again, or use the recovery code.",
};

function Outside({ keychain, state }: { keychain: PhoneKeychain; state: Extract<State, { k: "outside" | "waiting" }> }) {
  const { busy, run } = useRun(true);
  const [recovering, setRecovering] = useState(false);
  const useCode = <Button label="Use the recovery code" kind="outline" disabled={!!busy} onPress={() => setRecovering(true)} />;
  return (
    <>
      {state.k === "waiting" ? (
        <Said
          title="Approve this phone"
          lines={
            state.matched
              ? ["Now approve this phone on the other device. The keychain then opens here by itself."]
              : [
                  "On a device that can open your keychain, go to Settings › Keychain. Check that it shows these numbers.",
                  "Say that they match on both devices. If they differ, someone may be trying to read your keychain.",
                ]
          }
        >
          <Signs groups={state.numbers} row={3} label="The numbers" />
          {state.matched ? null : <Button label="They match" busy={busy === "match"} disabled={!!busy} onPress={() => void run("match", () => keychain.numbersMatch(state.numbers))} />}
          {useCode}
        </Said>
      ) : (
        <Said title="This phone cannot open your keychain" lines={[WHY[state.why]]}>
          <Button label="Ask to join" busy={busy === "ask"} disabled={!!busy} onPress={() => void run("ask", keychain.askToJoin)} />
          {useCode}
        </Said>
      )}
      <Group>
        <Row
          title="No approved device and no code"
          detail="Then nobody can open it, Arakun included. Delete it to make a new one."
          trailing={<Button label="Delete…" accessibilityLabel="Delete keychain" kind="danger" small busy={busy === "delete"} disabled={!!busy} onPress={() => askDelete(() => void run("delete", () => keychain.delete()))} />}
        />
      </Group>
      <Recover keychain={keychain} open={recovering} close={() => setRecovering(false)} />
    </>
  );
}

function Recover({ keychain, open, close }: { keychain: PhoneKeychain; open: boolean; close: () => void }) {
  const { busy, failed, run } = useRun(false);
  const [code, setCode] = useState("");
  const recover = async () => {
    if (!code.trim() || !(await run("recover", () => keychain.recover(code)))) return;
    setCode("");
    close();
  };
  return (
    <Sheet open={open} title="Use the recovery code" onClose={close}>
      <Text variant="callout" tone="textSubtle">
        Type or paste the newest code. This phone then becomes an approved device.
      </Text>
      <Field label="Recovery code" placeholder="Eight groups of four" value={code} onChange={setCode} onSubmit={() => void recover()} autoCapitalize="characters" editable={!busy} />
      <Problem why={failed} />
      <Button label="Open the keychain" busy={!!busy} disabled={!code.trim()} onPress={() => void recover()} />
    </Sheet>
  );
}

function askDelete(yes: () => void) {
  ask("Delete your keychain?", "Its secrets go from Arakun and from all your devices. Nobody can bring them back.", [
    { text: "Cancel", style: "cancel" },
    { text: "Delete", style: "destructive", onPress: yes },
  ]);
}

/** The recovery code, shown once: it stays until the person says they kept it. */
function NewCode({ keychain, code, removed }: { keychain: PhoneKeychain; code: string; removed?: string }) {
  const [kept, setKept] = useState(false);
  const copy = () =>
    void Clipboard.setStringAsync(code).then(
      () => {
        setKept(true);
        toast("Copied. Paste it somewhere safe, such as a password manager.");
      },
      () => toast("Could not copy it"),
    );
  return (
    <Said
      title="Save your recovery code"
      lines={[
        ...(removed ? [`${removed} can no longer open your keychain. This code replaces the old one.`] : []),
        "If you lose every approved device, only this code opens your keychain. Arakun cannot reset it, and shows it only now.",
      ]}
    >
      <Signs groups={code.split(" ")} row={4} label="Recovery code" />
      <Button label="Copy" icon="copy01" kind="outline" onPress={copy} />
      <Group>
        <Toggle title="I wrote it down" on={kept} onChange={setKept} />
      </Group>
      <Button label="Done" disabled={!kept} onPress={keychain.codeKept} />
    </Said>
  );
}

function Open({ keychain, state }: { keychain: PhoneKeychain; state: Extract<State, { k: "open" }> }) {
  const theme = useTheme();
  const router = useRouter();
  const environments = useEnvironments();
  const { busy, run } = useRun(true);
  const [query, setQuery] = useState("");
  const [comparing, setComparing] = useState("");
  const { contents, me, waiting } = state;
  const secrets = found(contents, query);
  const asking = waiting.find((d) => d.id === comparing);

  const remove = (d: Approved) =>
    ask(
      `Remove ${d.name}?`,
      "It can no longer open your keychain. It could read your secrets until now, so replace the ones that matter at their services.\n\nYou also get a new recovery code. The old one stops working.",
      [
        { text: "Cancel", style: "cancel" },
        { text: "Remove", style: "destructive", onPress: () => void run(d.id, () => keychain.removeDevice(d.id, d.name)) },
      ],
    );
  const newCode = () =>
    ask("Make a new recovery code?", "The old code stops working. Your devices keep theirs: nothing changes for them.", [
      { text: "Cancel", style: "cancel" },
      { text: "Make a new code", onPress: () => void run("code", keychain.newRecoveryCode) },
    ]);
  const answer = async (d: Asking, how: "approve" | "decline") => {
    if (await run(how, () => keychain[how](d.id))) setComparing("");
  };
  const close = useCallback(() => setComparing(""), []);

  return (
    <>
      {waiting.length ? (
        <Group label="Asks to join">
          {waiting.map((d) => (
            <Row
              key={d.id}
              icon="alert-circle"
              title={d.name}
              detail="Compare the numbers on both devices before you let it in."
              trailing={<Button label="Compare" accessibilityLabel={`Compare the numbers of ${d.name}`} kind="outline" small disabled={!!busy} onPress={() => setComparing(d.id)} />}
            />
          ))}
        </Group>
      ) : null}
      <View style={{ gap: theme.space.md }}>
        {contents.secrets.length >= SEARCH_FROM ? (
          <View style={{ marginHorizontal: -theme.space.xl }}>
            <SearchField label="Search secrets" value={query} onChange={setQuery} />
          </View>
        ) : null}
        <Group label="Secrets">
          {secrets.map((s) => (
            <Row
              key={s.id}
              title={s.name}
              detail={[s.hosts.join(", "), worksIn(s, environments)].filter(Boolean).join(" · ")}
              chevron
              onPress={() => router.push({ pathname: "/settings/secret", params: { id: s.id } })}
            />
          ))}
          {contents.secrets.length === 0 ? <Row title="No secrets yet" detail="Add an API key or a token your agents need." /> : null}
          {contents.secrets.length > 0 && secrets.length === 0 ? <Row title={`No secret matches “${query.trim()}”`} /> : null}
          <Row icon="add01" title="Add a secret" onPress={() => router.push("/settings/secret")} />
        </Group>
      </View>
      <Group label="Approved devices">
        {contents.devices.map((d) => (
          <Row
            key={d.id}
            title={d.name}
            detail={`Approved ${onDay(d.since)}`}
            trailing={
              d.id === me ? (
                <Text variant="caption" tone="textSubtle">
                  This phone
                </Text>
              ) : (
                <Button label="Remove" accessibilityLabel={`Remove ${d.name}`} kind="ghost" small busy={busy === d.id} disabled={!!busy} onPress={() => remove(d)} />
              )
            }
          />
        ))}
      </Group>
      <Group label="Recovery">
        <Row
          title="Recovery code"
          detail={`Made ${onDay(contents.code_made)}. The only way back if you lose every device.`}
          trailing={<Button label="Make a new code" kind="outline" small busy={busy === "code"} disabled={!!busy} onPress={newCode} />}
        />
        <Row
          title="Delete keychain"
          detail="Every secret, for all your devices."
          trailing={<Button label="Delete…" accessibilityLabel="Delete keychain" kind="danger" small busy={busy === "delete"} disabled={!!busy} onPress={() => askDelete(() => void run("delete", () => keychain.delete()))} />}
        />
      </Group>
      <Sheet open={!!asking} title={asking ? `Let ${asking.name} in?` : ""} onClose={close}>
        {asking ? (
          <>
            <Text tone="textSubtle">{`Check that ${asking.name} shows the same numbers. It can then read every secret in your keychain.`}</Text>
            <Signs groups={asking.numbers} row={3} label="The numbers" />
            <Text tone="textSubtle">If they differ, decline. Someone may be trying to read your keychain.</Text>
            <Button label="They match" busy={busy === "approve"} disabled={!!busy} onPress={() => void answer(asking, "approve")} />
            <Button label="Decline" kind="outline" busy={busy === "decline"} disabled={!!busy} onPress={() => void answer(asking, "decline")} />
          </>
        ) : null}
      </Sheet>
    </>
  );
}
