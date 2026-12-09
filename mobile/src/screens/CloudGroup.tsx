// The cloud environments on the Computers screen, as the phone page's
// CloudGroup (phone/src/components/CloudGroup.tsx) has them. An account with
// the `cloud` flag sees each environment by name and why it stopped, and the
// hours left this month, which they share. It makes another while its plan
// has room, wakes, stops or removes each, and chooses how long one task may
// run on each. Any other account sees the request for access instead, and
// where its request stands; without a linked GitHub account, why it can't ask.
import { useCallback, useEffect, useState } from "react";
import { Alert, Linking, TextInput, View } from "react-native";

import { useAccount } from "../account/AccountProvider";
import { AccountError, type AccountClient, type SessionToken } from "../account/client";
import {
  accessLine,
  canAsk,
  canMake,
  CLOUD_PRIVACY_URL,
  CLOUD_TERMS_URL,
  type Access,
  type CloudMachine,
  cloudRemoveQuestion,
  diskLine,
  GITHUB_TEXT,
  isStarting,
  limitLabel,
  machineLine,
  makeLine,
  MAX_REASON,
  NO_LIMIT_TEXT,
  RUN_LIMITS,
  type Usage,
  usageLine,
} from "../lib/cloud";
import { textStyles, useTheme } from "../theme";
import { Button, Group, Row, Text, toast } from "../ui";

export interface Cloud {
  /** Whether the account has the flag; null until `/me` says. */
  flagged: boolean | null;
  access: Access | null;
  /** Null when the host has none set up, or before the first answer. */
  machines: CloudMachine[] | null;
  usage: Usage | null;
  /** Runs one change with the session; the lists are read again after it. Says why when it fails. */
  act(change: (c: AccountClient, t: SessionToken) => Promise<unknown>): Promise<boolean>;
}

/** The account's cloud environments, or where its request for access stands. `flagged` is null until known. */
export function useCloud(flagged: boolean | null): Cloud {
  const { session, changed } = useAccount();
  const [access, setAccess] = useState<Access | null>(null);
  const [machines, setMachines] = useState<CloudMachine[] | null>(null);
  const [usage, setUsage] = useState<Usage | null>(null);
  // Bumped to read everything again at once, after a change.
  const [round, setRound] = useState(0);

  const ask = useCallback(
    async <T,>(call: (c: AccountClient, t: SessionToken) => Promise<T>, put: (v: T) => void) => {
      try {
        put(await session!.call(call));
      } catch (e) {
        if (e instanceof AccountError && e.kind === "signedOut") changed();
        // Anything else: nothing to show, as on the page.
      }
    },
    [session, changed],
  );

  useEffect(() => {
    if (!session?.signedIn || flagged !== false) return;
    void ask((c, t) => c.cloudAccess(t), setAccess);
  }, [session, flagged, ask, round]);

  // A new environment starts in the background: ask every 5 s until it runs, else every 30 s.
  const starting = !!machines?.some(isStarting);
  useEffect(() => {
    if (!session?.signedIn || !flagged) return;
    let live = true;
    const read = () => void ask((c, t) => c.cloudMachines(t), (v) => live && setMachines(v));
    read();
    const every = setInterval(read, starting ? 5_000 : 30_000);
    return () => {
      live = false;
      clearInterval(every);
    };
  }, [session, flagged, ask, round, starting]);

  useEffect(() => {
    if (!session?.signedIn || !flagged) return;
    let live = true;
    const read = () => void ask((c, t) => c.cloudUsage(t), (v) => live && setUsage(v));
    read();
    const every = setInterval(read, 60_000);
    return () => {
      live = false;
      clearInterval(every);
    };
  }, [session, flagged, ask, round]);

  const act = useCallback(
    async (change: (c: AccountClient, t: SessionToken) => Promise<unknown>) => {
      try {
        await session!.call(change);
        return true;
      } catch (e) {
        if (e instanceof AccountError && e.kind === "signedOut") changed();
        else toast(e instanceof Error ? e.message : String(e));
        return false;
      } finally {
        // Refused or not, another device may have changed the list meanwhile.
        setRound((n) => n + 1);
      }
    },
    [session, changed],
  );

  return { flagged, access, machines, usage, act };
}

/** The request for access, with an optional reason for the reviewer. Asking agrees to `terms`, the version the service named. */
function AskForm({ cloud, terms }: { cloud: Cloud; terms?: string }) {
  const theme = useTheme();
  const [reason, setReason] = useState("");
  const [asking, setAsking] = useState(false);
  const ask = async () => {
    setAsking(true);
    if (await cloud.act((c, t) => c.askCloudAccess(t, reason.trim(), terms))) toast("Asked for access");
    setAsking(false);
  };
  return (
    <View style={{ gap: theme.space.md, paddingHorizontal: theme.space.lg + theme.space.xxs, paddingBottom: theme.space.lg }}>
      <TextInput
        accessibilityLabel="What you would use it for"
        placeholder="What would you use it for? (optional)"
        placeholderTextColor={theme.color.textFaint}
        value={reason}
        onChangeText={setReason}
        maxLength={MAX_REASON}
        editable={!asking}
        multiline
        textAlignVertical="top"
        style={[
          textStyles.body,
          {
            color: theme.color.text,
            borderColor: theme.color.borderSubtle,
            borderWidth: 1,
            borderRadius: theme.radius.md,
            padding: theme.space.md,
            minHeight: theme.size.touch * 2,
          },
        ]}
      />
      <Text variant="callout" tone="textSubtle">
        Asking means you agree to the terms for cloud environments and to what is kept about them.
      </Text>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.md }}>
        <Button label="Read the terms" kind="ghost" small onPress={() => void Linking.openURL(CLOUD_TERMS_URL)} />
        <Button label="Read what is kept" kind="ghost" small onPress={() => void Linking.openURL(CLOUD_PRIVACY_URL)} />
        <Button label={asking ? "Asking…" : "Ask for access"} kind="outline" small busy={asking} disabled={asking} onPress={ask} />
      </View>
    </View>
  );
}

/** How long one task may run before `m` sleeps; the plan's default is marked until the owner chooses. */
function RunLimit({ m, cloud }: { m: CloudMachine; cloud: Cloud }) {
  const value = m.run_limit_minutes;
  const [busy, setBusy] = useState(false);
  if (value === undefined) return null;
  // A plan's default can be a length the owner cannot choose: it gets its own row while it holds.
  const choices = m.run_limit_default && !RUN_LIMITS.includes(value) ? [value, ...RUN_LIMITS] : RUN_LIMITS;
  const set = async (n: number | null) => {
    setBusy(true);
    await cloud.act((c, t) => c.setRunLimit(t, m.label, n));
    setBusy(false);
  };
  return (
    <Group label={`${m.name} sleeps after`}>
      {choices.map((n) => (
        <Row
          key={String(n)}
          title={`${limitLabel(n)}${n === value && m.run_limit_default ? " (plan default)" : ""}`}
          detail={n === value && n === null ? NO_LIMIT_TEXT : undefined}
          selected={n === value}
          disabled={busy}
          onPress={() => n !== value && void set(n)}
        />
      ))}
    </Group>
  );
}

function MachineRow({ m, cloud }: { m: CloudMachine; cloud: Cloud }) {
  const theme = useTheme();
  const [busy, setBusy] = useState<"" | "wake" | "sleep" | "remove">("");
  const run = async (action: "wake" | "sleep" | "remove") => {
    setBusy(action);
    await cloud.act((c, t) => c.cloudAction(t, m.label, action));
    setBusy("");
  };
  const remove = () =>
    Alert.alert(cloudRemoveQuestion(m.name), undefined, [
      { text: "Cancel", style: "cancel" },
      { text: "Remove", style: "destructive", onPress: () => void run("remove") },
    ]);
  // A stop the operator or the allowance made is lifted only there: waking would be refused.
  const canWake = !m.running && (m.stopped === null || m.stopped === "task_cap");
  const detail = [machineLine(m, cloud.usage), diskLine(m)].filter(Boolean).join("\n");
  return (
    <Row
      icon="server-stack01"
      title={m.name}
      detail={detail}
      trailing={
        <View style={{ gap: theme.space.xs, alignItems: "flex-end" }}>
          {m.running ? (
            <Button label={busy === "sleep" ? "Stopping…" : "Stop"} accessibilityLabel={`Stop ${m.name}`} kind="outline" small disabled={!!busy} onPress={() => void run("sleep")} />
          ) : canWake ? (
            <Button label={busy === "wake" ? "Waking…" : "Wake"} accessibilityLabel={`Wake ${m.name}`} kind="outline" small disabled={!!busy} onPress={() => void run("wake")} />
          ) : null}
          <Button label="Remove" accessibilityLabel={`Remove ${m.name}`} kind="ghost" small disabled={!!busy} onPress={remove} />
        </View>
      }
    />
  );
}

/** The Cloud group: nothing while unknown, or on a host with no cloud environments set up. */
export function CloudGroup({ cloud }: { cloud: Cloud }) {
  const [making, setMaking] = useState(false);
  if (cloud.flagged === null) return null;
  if (!cloud.flagged) {
    const a = cloud.access;
    if (!a) return null;
    return (
      <Group label="Cloud">
        <Row icon="server-stack01" title="Cloud environments" detail={accessLine(a)} />
        {a.github === false ? <Row title="A GitHub account is needed" detail={GITHUB_TEXT} /> : null}
        {a.github !== false && canAsk(a) ? <AskForm cloud={cloud} terms={a.terms} /> : null}
      </Group>
    );
  }
  const list = cloud.machines;
  if (list == null) return null;
  const u = cloud.usage;
  const make = async () => {
    setMaking(true);
    await cloud.act((c, t) => c.makeCloudMachine(t));
    setMaking(false);
  };
  return (
    <>
      <Group label="Cloud">
        {list.map((m) => (
          <MachineRow key={m.label} m={m} cloud={cloud} />
        ))}
        {canMake(list, u) ? (
          <Row
            icon="add01"
            title="New cloud environment"
            detail={makeLine(list, u)}
            trailing={<Button label={making ? "Making…" : list.length === 0 ? "Make one" : "Make another"} kind="outline" small busy={making} disabled={making} onPress={make} />}
          />
        ) : null}
        {u ? <Row icon="gauge" title={usageLine(u)} detail={u.message ?? undefined} /> : null}
      </Group>
      {list.map((m) => (
        <RunLimit key={m.label} m={m} cloud={cloud} />
      ))}
    </>
  );
}
