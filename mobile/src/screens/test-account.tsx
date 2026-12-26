// For screen tests: an account whose host answers from a table, and whose
// session is kept in memory.
import type { ReactNode } from "react";

import { AccountProvider } from "../account/AccountProvider";
import { AccountClient, type Request } from "../account/client";
import { ACCOUNT_HOST } from "../account/host";
import { AccountSession, type SessionStore } from "../account/session";

export function memoryStore(value: string | null = null): SessionStore & { value: string | null } {
  return {
    value,
    async load() {
      return this.value;
    },
    async save(v) {
      this.value = v;
      return true;
    },
  };
}

/** A path's answer, or a list of them given one per request (the last one stays). */
export type Answers = Record<string, [number, string] | [number, string][]>;

/** A host played by a function: the answer to each request. */
export type Host = (r: Request) => [number, string] | Promise<[number, string]>;

/** An account on a host that answers `answers`, signed in when `kept` is a session. */
export function testAccount(answers: Answers | Host = {}, kept: string | null = "kept") {
  const asked: Request[] = [];
  const store = memoryStore(kept);
  const client = new AccountClient(ACCOUNT_HOST, async (r) => {
    asked.push(r);
    if (typeof answers === "function") {
      const [status, text] = await answers(r);
      return { status, text };
    }
    const a = answers[`${r.method} ${new URL(r.url).pathname}`] ?? answers[new URL(r.url).pathname] ?? [404, ""];
    const [status, text] = Array.isArray(a[0]) ? ((a as [number, string][]).length > 1 ? (a as [number, string][]).shift()! : (a as [number, string][])[0]) : (a as [number, string]);
    return { status, text };
  });
  const open = () => AccountSession.open(client, store);
  const Provider = ({ children }: { children: ReactNode }) => <AccountProvider open={open}>{children}</AccountProvider>;
  return { asked, store, Provider };
}
