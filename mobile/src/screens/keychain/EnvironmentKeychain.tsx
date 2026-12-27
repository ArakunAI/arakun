// The secrets agents in one cloud environment can use, on its own screen, and
// Unlock where it asks first. The page in a browser has
// EnvironmentKeychain.web.tsx.
import { useRouter } from "expo-router";
import { useEffect } from "react";

import { type Act, useKeychainReads, useKeychainView, usePhoneKeychain } from "../../account/keychain";
import type { CloudKeychain, CloudMachine } from "../../lib/cloud";
import { forCloud, takenBack, trusts } from "../../lib/keychain/contents";
import { Button, Group, Row } from "../../ui";
import { Problem } from "./page";

/** `has`: what the service says it has, null until it answers. */
export function EnvironmentKeychain({ m, has }: { m: CloudMachine; has: CloudKeychain | null }) {
  const router = useRouter();
  const keychain = usePhoneKeychain();
  const { state, failed, giving } = useKeychainView(keychain);
  useKeychainReads(keychain, 30_000);
  useEffect(() => {
    if (has) void keychain?.compare(m, has);
  }, [keychain, m, has]);
  if (!keychain || !m.keychain || !state) return null;

  const open = () => router.push("/settings/keychain");
  if (state.k === "none") {
    return (
      <Group label="Keychain">
        <Row icon="square-lock02" title="No keychain yet" detail="Save an API key once. Agents here can then use it." chevron onPress={open} />
      </Group>
    );
  }
  const busy = giving.includes(m.label);
  const act = (what: Act) => () => void keychain.act(m, what);
  const contents = state.k === "open" ? state.contents : null;
  const unlocked = m.keychain === "unlocked";
  const given = unlocked ? (has?.secrets ?? []) : [];
  const mine = contents ? forCloud(contents, m.label) : [];
  const back = unlocked && contents ? takenBack(contents, m.label) : [];
  const why = failed[m.label] ?? "";
  const button = (label: string, name: string, what: Act, kind: "outline" | "ghost" = "ghost") => <Button label={label} accessibilityLabel={name} kind={kind} small disabled={busy} onPress={act(what)} />;

  let head;
  if (m.keychain === "update") head = <Row icon="square-lock02" title="Locked" detail="Its server is too old to keep a secret from an agent. Stop it, then wake it to update." />;
  else if (busy) head = <Row icon="square-lock02" title={unlocked ? "Unlocked" : "Locked"} detail="Changing its secrets…" />;
  else if (unlocked) {
    const line = given.length || back.length ? "Stays unlocked while it sleeps." : has ? "None of your secrets are for this environment." : undefined;
    head = <Row icon="square-lock02" title="Unlocked" detail={line} trailing={button("Lock", `Lock ${m.name}`, "lock", "outline")} />;
  } else if (!contents) head = null;
  else if (!trusts(contents, m.label)) {
    head = (
      <Row
        icon="square-lock02"
        title="New to your keychain"
        detail="Agents here cannot use your secrets until you unlock it. Unlock it only if you made it."
        trailing={button("Unlock", `Unlock ${m.name}`, "unlock", "outline")}
      />
    );
  } else head = <Row icon="square-lock02" title="Locked" detail="Unlocks by itself once it runs." trailing={why ? button("Try again", `Try again to unlock ${m.name}`, "give", "outline") : undefined} />;

  return (
    <>
      <Group label="Keychain">
        {head}
        {given.map((s) => {
          const entry = mine.find((e) => e.variable === s.variable);
          return <Row key={s.variable} title={s.name} detail={s.hosts.join(", ")} trailing={entry ? button("Take back", `Take back ${s.name}`, { takeBack: entry.id }) : undefined} />;
        })}
        {back.map((s) => (
          <Row key={s.id} title={s.name} detail="Taken back from here" trailing={button("Give back", `Give back ${s.name}`, { giveBack: s.id })} />
        ))}
        {contents ? <Row title="Open keychain" chevron onPress={open} /> : <Row title="This phone cannot open your keychain" detail="Go to Settings › Keychain to let it in." chevron onPress={open} />}
      </Group>
      {why ? <Problem why={why} /> : null}
    </>
  );
}
