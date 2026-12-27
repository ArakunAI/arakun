// The cloud environments on the Computers screen, as the phone page's
// CloudGroup (phone/src/components/CloudGroup.tsx) has them. An account with
// the `cloud` flag sees each environment by name and why it stopped, and the
// hours left this month, which they share. It makes another while its plan
// has room; each opens a screen of its own (CloudEnvironment.tsx). Any other account sees the request for access instead, and
// where its request stands; without a linked GitHub account, why it can't ask.
import { useRouter } from "expo-router";
import { useCallback, useEffect, useState } from "react";
import { Linking, TextInput, View } from "react-native";

import { useAccount } from "../account/AccountProvider";
import { AccountError, type AccountClient, type SessionToken } from "../account/client";
import { onEnvironmentKeychain, usePhoneKeychain } from "../account/keychain";
import { useAccountCall } from "../account/useAccountCall";
import {
  accessLine,
  canAsk,
  canMake,
  CLOUD_FLAG,
  CLOUD_PRIVACY_URL,
  CLOUD_TERMS_URL,
  type Access,
  type CloudMachine,
  diskLine,
  GITHUB_TEXT,
  isStarting,
  machineLine,
  makeLine,
  MAX_REASON,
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
  /** Whether the list was asked for and answered, or failed. */
  read: boolean;
  refresh(): void;
  /** Runs one change with the session; the lists are read again after it. Says why when it fails. */
  act(change: (c: AccountClient, t: SessionToken) => Promise<unknown>): Promise<boolean>;
}

// The screens that show cloud environments, each with a read of its own: a
// change on one is read again on all, the ones under it in the stack too.
const watching = new Set<() => void>();

/** Calls `read` after every change to a cloud environment, its secrets too. */
export function useOnCloudChange(read: () => void) {
  useEffect(() => {
    watching.add(read);
    const off = onEnvironmentKeychain(read);
    return () => {
      off();
      watching.delete(read);
    };
  }, [read]);
}

const askMe = (c: AccountClient, t: SessionToken) => c.me(t);

/** Whether the account has the `cloud` flag; null until `/me` says. */
export function useCloudFlag(): boolean | null {
  const me = useAccountCall(askMe).answer;
  if (me.k === "loading") return null;
  return me.k === "done" && Array.isArray(me.value.flags) && me.value.flags.includes(CLOUD_FLAG);
}

/** The account's cloud environments, or where its request for access stands. `flagged` is null until known. */
export function useCloud(flagged: boolean | null): Cloud {
  const { session, changed } = useAccount();
  const [access, setAccess] = useState<Access | null>(null);
  const [machines, setMachines] = useState<CloudMachine[] | null>(null);
  const [usage, setUsage] = useState<Usage | null>(null);
  // Bumped to read everything again at once, after a change.
  const [round, setRound] = useState(0);
  const refresh = useCallback(() => setRound((n) => n + 1), []);
  useOnCloudChange(refresh);
  const [read, setRead] = useState(false);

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
    const again = async () => {
      await ask((c, t) => c.cloudMachines(t), (v) => live && setMachines(v));
      if (live) setRead(true);
    };
    void again();
    const every = setInterval(again, starting ? 5_000 : 30_000);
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
        for (const again of watching) again();
      }
    },
    [session, changed],
  );

  return { flagged, access, machines, usage, read, refresh, act };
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

function MachineRow({ m, cloud }: { m: CloudMachine; cloud: Cloud }) {
  const router = useRouter();
  return (
    <Row
      icon="server-stack01"
      title={m.name}
      detail={[machineLine(m, cloud.usage), diskLine(m)].filter(Boolean).join("\n")}
      chevron
      onPress={() => router.push({ pathname: "/computers/[label]", params: { label: m.label } })}
    />
  );
}

/** The Cloud group: nothing while unknown, or on a host with no cloud environments set up. */
export function CloudGroup({ cloud }: { cloud: Cloud }) {
  const keychain = usePhoneKeychain();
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
    let made = null as CloudMachine | null;
    await cloud.act(async (c, t) => {
      made = await c.makeCloudMachine(t);
    });
    setMaking(false);
    // Made here, so its secrets need no question.
    if (made) void keychain?.environment(made.label, true);
  };
  return (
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
  );
}
