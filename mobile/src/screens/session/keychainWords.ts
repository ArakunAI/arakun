// Lines about the keychain on the secret card, in the desktop card's words.
import type { Known } from "../../lib/keychain/known";
import { hostsTyped } from "../../lib/keychain/contents";

/** After a save whose request had ended meanwhile. */
export const NOW_KEPT = "The secret is in your keychain.";
/** After a save whose answer did not go out. */
export const NOT_KEPT = "It is in your keychain, but the agent did not get it yet.";

/** What Only this time does; for a key Arakun knows, what the keychain would add. */
export function onceLine(known: Known | null): string {
  if (!known) return "The agent gets it for this. Next time you type it again.";
  // As they are said: "an npm token", "an xAI API key".
  const a = /^([AO]|npm|xAI)/.test(known.name) ? "an" : "a";
  return `This is ${a} ${known.name}. Save it to your keychain, and agents in your other projects can ask for it too.`;
}

/** Where a new secret works, as the card has it now. */
export function whereLine(cloud: boolean, hosts: string): string {
  if (!cloud) return "Works on your computers only.";
  const list = hostsTyped(hosts);
  return `Works at ${list.length ? list.join(", ") : "the hosts below"}, on your computers and in every cloud environment.`;
}

export function replaceLine(names: readonly string[]): string {
  if (names.length === 1) return `Your keychain has a secret named ${names[0]}. This value takes its place. Where it works stays the same.`;
  return `Your keychain has secrets named ${names.join(" and ")}. These values take their place. Where they work stays the same.`;
}
