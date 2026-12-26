// Lines about a secret, in the desktop's words.
import type { CloudMachine } from "../../lib/cloud";
import type { Contents, Entry } from "../../lib/keychain/contents";

type Named = Pick<CloudMachine, "label" | "name">;

/** Where a secret works: "every cloud environment and your computers". */
export function worksIn(s: Entry, environments: readonly Named[]): string {
  const names = (labels: readonly string[]) => labels.map((l) => environments.find((e) => e.label === l)?.name ?? "a cloud environment").join(", ");
  const computers = s.computers ?? true;
  if (s.cloud === "every") {
    const except = names(s.except ?? []);
    if (except) return `every cloud environment except ${except}${computers ? ", and your computers" : ""}`;
    return `every cloud environment${computers ? " and your computers" : ""}`;
  }
  const only = names(s.cloud.only);
  if (only) return `${only}${computers ? " and your computers" : ""}`;
  return computers ? "your computers only" : "nowhere";
}

/** The secrets a search leaves, by name: it reads names, hosts and variables. */
export function found(contents: Contents, query: string): Entry[] {
  const q = query.trim().toLowerCase();
  return contents.secrets
    .filter((s) => [s.name, s.variable, ...s.hosts].some((x) => x.toLowerCase().includes(q)))
    .sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
}

/** The hosts typed in one field, split at commas and spaces. */
export const hostsTyped = (text: string) => text.split(/[\s,]+/).filter(Boolean);

export const onDay = (unix: number) => new Date(unix * 1000).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
