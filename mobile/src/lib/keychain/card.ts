// The keychain on the card with which an agent asks for a secret: what is
// saved for what the person typed and chose, and which saved secret fits. An
// agent's hosts are only ever shown. One that was tricked could otherwise have
// a key sent to a host of someone else's choice.
import { type Contents, type Draft, draftOf, type Entry, forCloud, hostsTyped, MAX_NAME, variableFor } from "./contents";
import { known, type Known } from "./known";

/** What the agent asks for. An older computer sends no `variable` and no `hosts`. */
export interface Asked {
  label: string;
  fields: { name: string; label: string }[];
  variable?: string | null;
  hosts?: string[] | null;
}

/** What the person did on the card. Null is what they left as it was filled in. */
export interface Typed {
  values: string[];
  name: string | null;
  /** Whether cloud environments get it too. */
  cloud: boolean | null;
  hosts: string | null;
  /** By field. */
  variables: Record<number, string>;
}

export const UNTOUCHED: Omit<Typed, "values"> = { name: null, cloud: null, hosts: null, variables: {} };

export interface Plan {
  /** In the Name field. */
  name: string;
  /** What each field's secret is called: "Staging DB (User)" when there are several. */
  names: string[];
  known: Known | null;
  cloud: boolean;
  /** In the hosts field. */
  hosts: string;
  variables: string[];
  /** The agent's hosts that are not in the field. */
  suggested: string[];
  /** The secrets whose place these take. */
  replaces: Entry[];
  /** One for each field, in its order. */
  drafts: Draft[];
}

/** The longest name that leaves room for the field's. */
export const nameRoom = (asked: Asked) => MAX_NAME - (asked.fields.length > 1 ? Math.max(...asked.fields.map((f) => [...f.label].length + 3)) : 0);

/**
 * What a save does. `ids` are those the card gave its secrets, so a second try
 * is not a second secret. `contents` is null while there is no keychain yet,
 * and `inCloud` says that the agent runs in a cloud environment.
 */
export function plan(asked: Asked, typed: Typed, ids: readonly string[], contents: Contents | null, inCloud: boolean): Plan {
  const { fields } = asked;
  const one = fields.length === 1;
  const service = one ? known(typed.values[0]) : null;
  const name = typed.name ?? [...asked.label].slice(0, Math.max(0, nameRoom(asked))).join("").trim();
  const names = fields.map((f) => (one ? name.trim() : `${name.trim()} (${f.label})`));
  // An agent there gets nothing that no cloud environment gets.
  const cloud = inCloud || (typed.cloud ?? !!service);
  const hosts = typed.hosts ?? service?.hosts.join(", ") ?? "";
  const variable = (i: number) => service?.variable ?? ((one && asked.variable) || variableFor(one ? names[i] : `${asked.variable || name} ${fields[i].label}`));
  const variables = fields.map((_, i) => typed.variables[i] ?? variable(i));
  const list = hostsTyped(hosts);
  const suggested = service ? [] : (asked.hosts ?? []).filter((h) => !list.includes(h));
  const same = (s: Entry, called: string) => !ids.includes(s.id) && s.name.toLowerCase() === called.toLowerCase();
  const had = names.map((called) => contents?.secrets.find((s) => same(s, called)));
  const drafts = fields.map((_, i): Draft => {
    const value = typed.values[i];
    const old = had[i];
    if (old) return { ...draftOf(old), value };
    return { id: ids[i], name: names[i], variable: cloud ? variables[i] : "", hosts: cloud ? list : [], value, cloud: cloud ? "every" : { only: [] }, computers: true, was: null };
  });
  return { name, names, known: service, cloud, hosts, variables, suggested, replaces: had.filter((s) => !!s), drafts };
}

/** The secrets an agent can use in the cloud environment `label`, or on the person's computers when that is null. */
export const usable = (c: Contents, label: string | null): Entry[] => (label === null ? c.secrets.filter((s) => s.computers ?? true) : forCloud(c, label));

/** The one of `secrets` that is what the agent asks for, by its name or else by its variable. */
export function match(secrets: readonly Entry[], asked: Asked): Entry | undefined {
  const label = asked.label.trim().toLowerCase();
  return secrets.find((s) => s.name.toLowerCase() === label) ?? secrets.find((s) => !!asked.variable && s.variable === asked.variable);
}
