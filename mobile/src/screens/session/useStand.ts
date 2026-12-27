// Whether the keychain can take a secret for the agent that asks, and what
// helps when it cannot.
import { useRouter } from "expo-router";
import { useEffect } from "react";

import type { AccountClient, SessionToken } from "../../account/client";
import { onEnvironmentKeychain, type PhoneKeychain, type View } from "../../account/keychain";
import { usePicked } from "../../account/picked";
import { useAccountCall } from "../../account/useAccountCall";
import type { CloudMachine } from "../../lib/cloud";
import { type Contents, trusts } from "../../lib/keychain/contents";

export type Stand =
  | { k: "open" }
  /** None yet. A save makes it. */
  | { k: "none"; say: string }
  | { k: "stuck"; say: string; go?: { label: string; act: () => void } };

export interface Standing {
  stand: Stand;
  /** What this phone can use for the agent now; null when that is nothing. */
  contents: Contents | null;
  /** The cloud environment the agent runs in; null on a computer or server. */
  cloud: CloudMachine | null;
  /** The account's cloud environments, for their names. */
  machines: readonly CloudMachine[];
}

const STAYS = "What you typed stays here.";
const askMachines = (c: AccountClient, t: SessionToken) => c.cloudMachines(t);

export function useStand(keychain: PhoneKeychain | null, view: View): Standing {
  const router = useRouter();
  const label = usePicked()?.label;
  const { answer, refresh } = useAccountCall(askMachines);
  const lost = answer.k === "failed" || answer.k === "blocked";
  useEffect(() => onEnvironmentKeychain(refresh), [refresh]);
  useEffect(() => {
    if (!lost) return;
    const every = setInterval(refresh, 15_000);
    return () => clearInterval(every);
  }, [lost, refresh]);

  const { state, error, offline } = view;
  const machines = answer.k === "done" ? (answer.value ?? []) : [];
  const cloud = machines.find((m) => m.label === label) ?? null;
  const at = (stand: Stand, contents: Contents | null = null): Standing => ({ stand, contents, cloud, machines });
  const stuck = (say: string, go?: string, act?: () => void) => at({ k: "stuck", say, go: go && act ? { label: go, act } : undefined });
  const openKeychain = () => router.push("/settings/keychain");

  if (!keychain) return stuck(`Sign in to your Arakun account to use a keychain. ${STAYS}`, "Sign in", () => router.push("/signin"));
  // Not known where the agent is, so not known what it may get.
  if (lost || (error && (offline || !state))) {
    const again = () => {
      void keychain.refresh();
      if (lost) refresh();
    };
    const why = error && !offline ? `Your keychain cannot be changed now. ${error}` : "No connection, so your keychain cannot be changed now.";
    return stuck(`${why} ${STAYS}`, "Try again", again);
  }
  if (!state || answer.k === "loading") return stuck("Reading your keychain…");
  if (state.k === "none") {
    // A new keychain gives an environment nothing until the person unlocks it.
    if (cloud) return stuck(`You have no keychain yet. Make one first, then unlock ${cloud.name}. ${STAYS}`, "Open Keychain", openKeychain);
    return at({ k: "none", say: "You have no keychain yet. Arakun makes one, encrypted on this phone, and then shows you its recovery code." });
  }
  if (state.k !== "open") return stuck(`This phone cannot open your keychain yet. Let it in under Settings › Keychain. ${STAYS}`, "Open Keychain", openKeychain);
  if (cloud) {
    const openIt = () => router.push({ pathname: "/computers/[label]", params: { label: cloud.label } });
    if (cloud.keychain === "update") return stuck(`${cloud.name}'s server is too old to keep a secret from an agent. Stop it, then wake it to update.`, `Open ${cloud.name}`, openIt);
    if (!trusts(state.contents, cloud.label)) return stuck(`${cloud.name} does not get your secrets yet. Unlock it first. It then gets the others too.`, `Open ${cloud.name}`, openIt);
  }
  return at({ k: "open" }, state.contents);
}
