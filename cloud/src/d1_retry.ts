// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// D1 leaves retrying a transient failure to the caller: a dropped connection,
// or the database's object restarting under a deploy or a storage reset. This
// wraps a binding so a read that meets one is tried again.
//
// Only reads are retried, and the writes a caller marks `idempotent`. A lost
// connection can come after a write committed, and not every write here is
// safe to run twice. "Overloaded" is not retried either: more tries would only
// add to the queue that caused it.

/// Messages D1 gives for a failure that a new try may not meet. "internal
/// error;" is the one it gives, with a reference, when it says nothing more.
const TRANSIENT = [
  "Network connection lost",
  "ReadableStream received over RPC disconnected prematurely",
  "storage caused object to be reset",
  "reset because its code was updated",
  "internal error;",
];

/// Tries in all, the first included.
const TRIES = 3;

/// The longest wait before the second try; each later one may wait twice as
/// long. Full jitter: a deploy restarts every database's object at once, and
/// the Workers that saw it should not come back in step.
const BASE_MS = 50;

type Wait = (ms: number) => Promise<void>;

const sleep: Wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/// The binding's own statement behind each wrapped one, for `batch`, which
/// takes only statements the binding made.
const natives = new WeakMap<object, D1PreparedStatement>();

/// Whether each wrapped statement may be tried again.
const retriesOf = new WeakMap<object, boolean>();

/// Each wrapped statement, made again as one that is retried.
const retriedOf = new WeakMap<object, () => D1PreparedStatement>();

/// `db`, with its reads retried. `wait` and `random` are for the tests.
export function retrying(db: D1Database, wait: Wait = sleep, random: () => number = Math.random): D1Database {
  const again = <T>(retries: boolean, run: () => Promise<T>) => (retries ? withRetries(run, wait, random) : run());
  const wrap = (target: Pick<D1Database, "prepare" | "batch">) => ({
    prepare: (query: string) => statement(target.prepare(query), reads(query), again),
    batch: <T>(stmts: D1PreparedStatement[]) =>
      again(
        stmts.every((s) => retriesOf.get(s) === true),
        () => target.batch<T>(stmts.map((s) => natives.get(s) ?? s)),
      ),
  });
  return {
    ...wrap(db),
    exec: (query: string) => db.exec(query),
    dump: () => db.dump(),
    withSession(constraint?: string) {
      const session = db.withSession(constraint);
      return { ...wrap(session), getBookmark: () => session.getBookmark() };
    },
  } as D1Database;
}

/// `stmt`, retried like a read: for a write that does the same when it runs
/// twice, such as an insert with ON CONFLICT DO NOTHING whose caller looks the
/// row up when nothing changed.
export function idempotent(stmt: D1PreparedStatement): D1PreparedStatement {
  return retriedOf.get(stmt)?.() ?? stmt;
}

function statement(
  native: D1PreparedStatement,
  retries: boolean,
  again: <T>(retries: boolean, run: () => Promise<T>) => Promise<T>,
): D1PreparedStatement {
  const wrapped = {
    bind: (...values: unknown[]) => statement(native.bind(...values), retries, again),
    first: (column?: string) => again(retries, () => (column === undefined ? native.first() : native.first(column))),
    run: () => again(retries, () => native.run()),
    all: () => again(retries, () => native.all()),
    raw: (options?: { columnNames?: boolean }) => again(retries, () => native.raw(options as { columnNames?: false })),
  } as unknown as D1PreparedStatement;
  natives.set(wrapped, native);
  retriesOf.set(wrapped, retries);
  retriedOf.set(wrapped, () => statement(native, true, again));
  return wrapped;
}

/// A statement that cannot write: a SELECT, or a WITH whose body is one. A
/// write keyword anywhere in a WITH counts as a write, even inside a string:
/// a read that is not retried only costs what it does today.
function reads(query: string): boolean {
  const sql = query.trimStart();
  if (/^select\b/i.test(sql)) return true;
  return /^with\b/i.test(sql) && !/\b(insert|update|delete|replace)\b/i.test(sql);
}

async function withRetries<T>(run: () => Promise<T>, wait: Wait, random: () => number): Promise<T> {
  for (let attempt = 1; ; attempt++) {
    try {
      return await run();
    } catch (e) {
      if (attempt >= TRIES || !transient(e)) throw e;
      await wait(random() * BASE_MS * 2 ** (attempt - 1));
    }
  }
}

function transient(e: unknown): boolean {
  const message = String(e instanceof Error ? e.message : e);
  return TRANSIENT.some((m) => message.includes(m));
}

/// `env` with its D1 binding retrying, for a Worker's handlers and its
/// Durable Objects' constructors.
export function retryingEnv<E extends { DB: D1Database }>(env: E): E {
  return { ...env, DB: retrying(env.DB) };
}
