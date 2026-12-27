// What a browser can say about an environment's secrets: a browser cannot
// open the keychain (see account/keychain.web.ts), so it changes none.
import type { CloudKeychain, CloudMachine } from "../../lib/cloud";
import { Group, Row } from "../../ui";

export function EnvironmentKeychain({ m, has }: { m: CloudMachine; has: CloudKeychain | null }) {
  if (!m.keychain) return null;
  const names = m.keychain === "unlocked" ? (has?.secrets ?? []).map((s) => s.name).join(", ") : "";
  return (
    <Group label="Keychain">
      <Row icon="square-lock02" title={m.keychain === "unlocked" ? "Unlocked" : "Locked"} detail={names || "The Arakun app on your computer or phone unlocks it."} />
    </Group>
  );
}
