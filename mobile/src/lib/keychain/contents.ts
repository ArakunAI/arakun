// What a keychain holds once it is open, and what may go in it, by the rules
// of core/src/keychain/contents.rs. A field this app does not know stays as
// it is, so a save here does not drop what a newer Arakun added.
import { utf8ToBytes } from "@noble/hashes/utils.js";

import { planSignIn } from "./known";

export const MAX_SECRETS = 100;
export const MAX_BYTES = 256 * 1024;
export const MAX_VALUE = 8 * 1024;
export const MAX_NAME = 60;
const MAX_VARIABLE = 64;
const MAX_HOSTS = 10;

/** Which cloud environments get a secret: every one, or those with these labels. */
export type Where = "every" | { only: string[] };

export interface Entry {
  id: string;
  name: string;
  /** The environment variable agents get it in. Can be empty when no cloud environment gets it, and so can the hosts. */
  variable: string;
  /** Where a cloud environment may send it: `api.stripe.com`, or `*.example.com` for every name below one. */
  hosts: string[];
  value: string;
  cloud: Where;
  /** The cloud environments it was taken back from while it is for every. */
  except?: string[];
  /** Agents on the person's computers may ask for it. Left out means yes. */
  computers?: boolean;
  /** Unix seconds of the last change. */
  changed: number;
}

export interface Approved {
  id: string;
  name: string;
  /** Unix seconds. */
  since: number;
}

export interface Contents {
  secrets: Entry[];
  devices: Approved[];
  /** The cloud environments that get their secrets without asking. */
  environments: string[];
  /** When the recovery code that works now was made, in Unix seconds. */
  code_made: number;
}

/** A secret as the form gives it. */
export interface Draft {
  /** `newId()` for a new secret. */
  id: string;
  name: string;
  variable: string;
  hosts: string[];
  /** Null keeps the value an existing secret has. */
  value: string | null;
  cloud: Where;
  computers: boolean;
  /** `changed` of the secret the form opened with. */
  was: number | null;
}

/** One edit, made on the newest contents, again when another device saved in between. */
export type Change =
  | { save: Draft }
  /** All of them or none, such as the user name and password of one card. */
  | { saveAll: Draft[] }
  | { delete: string }
  /** This cloud environment gets its secrets without asking from now on, or asks first again. */
  | { trust: string }
  | { distrust: string }
  /** It is gone from the account. */
  | { forget: string }
  | { takeBack: { id: string; label: string } }
  | { giveBack: { id: string; label: string } };

/** Why a secret cannot be saved, in words to show. */
export class Refused extends Error {}

export function parseContents(plain: string): Contents | null {
  let c: Partial<Contents>;
  try {
    c = JSON.parse(plain) as Partial<Contents>;
  } catch {
    return null;
  }
  if (!c || typeof c !== "object" || Array.isArray(c)) return null;
  const { secrets = [], devices = [], environments = [], code_made = 0 } = c;
  if (![secrets, devices, environments].every(Array.isArray)) return null;
  const whole = (s: Entry) => [s?.id, s?.name, s?.variable, s?.value].every((v) => typeof v === "string") && Array.isArray(s.hosts) && (s.cloud === "every" || Array.isArray(s.cloud?.only));
  if (!secrets.every(whole)) return null;
  return { ...c, secrets, devices, environments, code_made };
}

export const covers = (w: Where, label: string) => w === "every" || w.only.includes(label);
const takenFrom = (s: Entry, label: string) => (s.except ?? []).includes(label);

/** Whether one environment could get both. One chosen for an environment goes before one for every. */
function meets(a: Where, b: Where): boolean {
  if (a === "every" || b === "every") return a === b;
  return a.only.some((l) => b.only.includes(l));
}

export const trusts = (c: Contents, label: string) => c.environments.includes(label);

/** The secrets the cloud environment `label` gets, one for each variable. */
export function forCloud(c: Contents, label: string): Entry[] {
  const given = c.secrets.filter((s) => covers(s.cloud, label) && !takenFrom(s, label));
  const out: Entry[] = [];
  for (const s of [...given.filter((s) => s.cloud !== "every"), ...given.filter((s) => s.cloud === "every")]) {
    if (!out.some((o) => o.variable === s.variable)) out.push(s);
  }
  return out;
}

/** The secrets for every cloud environment that `label` does not get. */
export const takenBack = (c: Contents, label: string) => c.secrets.filter((s) => takenFrom(s, label));

/** `c` with `change` made, and whether it wrote over a change another device made to the same secret. */
export function applied(c: Contents, change: Change, now: number): { contents: Contents; clash: boolean } {
  const secrets = (f: (s: Entry) => Entry) => ({ contents: { ...c, secrets: c.secrets.map(f) }, clash: false });
  const environments = (list: string[]) => ({ contents: { ...c, environments: list }, clash: false });
  const without = (list: readonly string[], label: string) => list.filter((l) => l !== label);
  if ("save" in change) return save(c, change.save, now);
  if ("saveAll" in change) {
    let all = { contents: c, clash: false };
    for (const d of change.saveAll) {
      const next = save(all.contents, d, now);
      all = { contents: next.contents, clash: all.clash || next.clash };
    }
    return all;
  }
  if ("delete" in change) return { contents: { ...c, secrets: c.secrets.filter((s) => s.id !== change.delete) }, clash: false };
  if ("trust" in change) return environments([...without(c.environments, change.trust), change.trust]);
  if ("distrust" in change) return environments(without(c.environments, change.distrust));
  if ("forget" in change) {
    const gone = change.forget;
    const next = secrets((s) => ({ ...withExcept(s, without(s.except ?? [], gone)), cloud: s.cloud === "every" ? s.cloud : { only: without(s.cloud.only, gone) } }));
    return { contents: { ...next.contents, environments: without(c.environments, gone) }, clash: false };
  }
  if ("takeBack" in change) {
    const { id, label } = change.takeBack;
    return secrets((s) => {
      if (s.id !== id) return s;
      if (s.cloud !== "every") return { ...s, cloud: { only: without(s.cloud.only, label) } };
      return withExcept(s, [...without(s.except ?? [], label), label]);
    });
  }
  const { id, label } = change.giveBack;
  return secrets((s) => (s.id === id ? withExcept(s, without(s.except ?? [], label)) : s));
}

/** `s` with this `except`, left out when empty, as core writes it. */
function withExcept(s: Entry, except: string[]): Entry {
  const { except: _, ...rest } = s;
  return except.length ? { ...rest, except } : rest;
}

/** The secret as it is, to change a part of it. Its value stays. */
export const draftOf = (s: Entry): Draft => ({ id: s.id, name: s.name, variable: s.variable, hosts: s.hosts, value: null, cloud: s.cloud, computers: s.computers ?? true, was: s.changed });

function save(c: Contents, d: Draft, now: number): { contents: Contents; clash: boolean } {
  const had = c.secrets.find((s) => s.id === d.id);
  const value = d.value ?? had?.value;
  if (value === undefined) throw new Refused("Enter the secret.");
  // Only a cloud environment is held to the hosts and has the variable.
  const local = d.cloud !== "every" && !d.cloud.only.length;
  const entry: Entry = withExcept(
    {
      ...had,
      id: d.id,
      name: d.name.trim(),
      variable: d.variable.trim(),
      hosts: local && !d.hosts.some((h) => h.trim()) ? [] : checkHosts(d.hosts),
      value: checkValue(value),
      cloud: d.cloud,
      computers: d.computers,
      changed: now,
    },
    d.cloud === "every" ? (had?.except ?? []) : [],
  );
  if (!local || entry.variable) checkVariable(entry.variable);
  if (!entry.name) throw new Refused("Give it a name.");
  if ([...entry.name].length > MAX_NAME || /\p{Cc}/u.test(entry.name)) throw new Refused(`A name is one line of at most ${MAX_NAME} characters.`);
  for (const s of c.secrets) {
    if (s.id === d.id) continue;
    if (s.name.toLowerCase() === entry.name.toLowerCase()) throw new Refused(`The keychain already has a secret named ${s.name}.`);
    if (s.variable === entry.variable && meets(s.cloud, entry.cloud)) throw new Refused(`${s.name} already uses ${entry.variable} in the same cloud environments.`);
  }
  if (!had && c.secrets.length >= MAX_SECRETS) throw new Refused(FULL);
  // A secret that is gone or that changed since the form opened: this save wins.
  const clash = d.was !== null && d.was !== had?.changed;
  const secrets = had ? c.secrets.map((s) => (s.id === d.id ? entry : s)) : [...c.secrets, entry];
  return { contents: { ...c, secrets }, clash };
}

export const FULL = `The keychain is full. It holds ${MAX_SECRETS} secrets and ${MAX_BYTES / 1024} KB. Delete one first.`;
const PLAN = "The keychain takes no Claude plan sign-in: Anthropic does not let other apps store one. Use an API key, or sign in to Claude Code in the cloud environment.";

/** Variables that change how programs run, or that Arakun and the agents set themselves. */
const RESERVED = new Set(
  "PATH HOME SHELL USER LOGNAME TERM LANG TMPDIR ENV BASH_ENV IFS NODE_OPTIONS NODE_EXTRA_CA_CERTS PYTHONPATH PYTHONHOME PYTHONSTARTUP RUSTC_WRAPPER HTTP_PROXY HTTPS_PROXY ALL_PROXY NO_PROXY".split(" "),
);

export function checkVariable(name: string): void {
  if (!/^[A-Z][A-Z0-9_]*$/.test(name) || name.length > MAX_VARIABLE) {
    throw new Refused(name ? `${name} is not a variable name. Use capital letters, digits and _, such as STRIPE_API_KEY.` : "Give it a variable, such as STRIPE_API_KEY.");
  }
  if (name === "CLAUDE_CODE_OAUTH_TOKEN") throw new Refused(PLAN);
  if (RESERVED.has(name) || /^(LD|DYLD|GIT|SSL|ARAKUN)_/.test(name) || name.endsWith("_BASE_URL")) {
    throw new Refused(`${name} changes how programs run, so a secret cannot use it.`);
  }
}

/** The value without the space around it a paste brings along. It goes in a header, so it is one line of plain characters. */
function checkValue(value: string): string {
  const v = value.trim();
  if (!v) throw new Refused("Enter the secret.");
  if (utf8ToBytes(v).length > MAX_VALUE) throw new Refused(`A secret is at most ${MAX_VALUE / 1024} KB.`);
  if (!/^[\x20-\x7e]*$/.test(v)) throw new Refused("A secret is one line of letters, digits and signs.");
  if (planSignIn(v)) throw new Refused(PLAN);
  return v;
}

/** The hosts typed in one field, split at commas and spaces. */
export const hostsTyped = (text: string) => text.split(/[\s,]+/).filter(Boolean);

/** A variable for a secret called `name`: `GITHUB_TOKEN` for "GitHub token". Empty when the name gives none. */
export function variableFor(name: string): string {
  const variable = name.split(/[^a-z0-9]+/i).filter(Boolean).join("_").toUpperCase();
  try {
    checkVariable(variable);
    return variable;
  } catch {
    return "";
  }
}

export function checkHosts(given: readonly string[]): string[] {
  const hosts: string[] = [];
  for (const h of given) {
    const host = h.trim().replace(/\.+$/, "").toLowerCase();
    if (!host) continue;
    const name = host.replace(/^\*\./, "");
    if (!isHost(name)) throw new Refused(`${h.trim()} is not a host. Use a name such as api.stripe.com or *.example.com.`);
    // GitHub has its own sign-in in a cloud environment, and Arakun's own hosts take the account's session.
    if (/(^|\.)arakun\.(ai|dev)$/.test(name) || ["github.com", "api.github.com", "*.github.com"].includes(host)) {
      throw new Refused(`A secret cannot be sent to ${host}. Cloud environments sign in to GitHub and Arakun by themselves.`);
    }
    if (!hosts.includes(host)) hosts.push(host);
  }
  if (!hosts.length) throw new Refused("Add a host the secret may be sent to.");
  if (hosts.length > MAX_HOSTS) throw new Refused(`A secret has at most ${MAX_HOSTS} hosts.`);
  return hosts;
}

/** A full DNS name, not an address or a name only one network knows. */
function isHost(name: string): boolean {
  const labels = name.split(".");
  return name.length <= 253 && labels.length >= 2 && labels.every((l) => /^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$/.test(l)) && /^[a-z].+$/.test(labels[labels.length - 1]);
}
