// Giving a cloud environment its secrets, by the rules of
// core/src/keychain/unlock.rs: only one the keychain lists gets them without
// asking, so the server cannot invent one to collect secrets.
import type { CloudKeychain, CloudMachine } from "../cloud";
import { type Contents, type Entry, forCloud, trusts } from "./contents";

/** Whether `m` can take secrets now. The first ones need it awake, for its key; later ones reach it asleep too. */
export const takes = (m: CloudMachine) => m.keychain === "unlocked" || (m.keychain === "locked" && m.running && !m.installing);

/** A mark of these secrets with their values, to tell when they changed. Kept in memory only. */
export const print = (secrets: readonly Entry[]) => JSON.stringify(secrets.map((s) => [s.name, s.variable, s.hosts, s.value]));

/** The environments whose secrets a change from `before` to `after` changed. */
export function changedFor(before: Contents, after: Contents): string[] {
  return after.environments.filter((l) => print(forCloud(before, l)) !== print(forCloud(after, l)));
}

/** How far a device's clock may be behind the service's before a change on it looks older than it is, in seconds. */
const CLOCKS = 600;

/** Whether an unlocked environment may have other secrets than these. The service does not tell the values, so one that changed lately counts. */
export function differs(has: CloudKeychain, secrets: readonly Entry[]): boolean {
  if (has.state !== "unlocked") return true;
  const what = (list: readonly { name: string; variable: string; hosts: string[] }[]) => JSON.stringify(list.map((s) => [s.name, s.variable, s.hosts]).sort());
  return what(has.secrets) !== what(secrets) || secrets.some((s) => s.changed + CLOCKS > (has.at ?? 0));
}

/** Whether to give `m` its secrets without asking. `stale`: what it has is from before a change here. */
export function due(c: Contents, m: CloudMachine, stale: boolean): boolean {
  return trusts(c, m.label) && takes(m) && (m.keychain === "locked" || stale);
}
