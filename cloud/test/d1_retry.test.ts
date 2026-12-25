// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Retrying D1 reads on transient errors (src/d1_retry.ts): a fake binding
// fails as D1 does, and the real local D1 checks that the wrapper still
// passes everything through.
import { env } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { idempotent, retrying } from "../src/d1_retry";

const LOST = "D1_ERROR: Network connection lost.";

/// A binding whose queries fail with `errors`, in order, then answer.
/// `calls` counts the queries that reached it.
function flaky(errors: string[]) {
  const calls = { count: 0 };
  const answer = async <T>(value: T): Promise<T> => {
    calls.count++;
    const next = errors.shift();
    if (next) throw new Error(next);
    return value;
  };
  const statement = (sql: string): D1PreparedStatement =>
    ({
      sql,
      bind: () => statement(sql),
      first: () => answer({ sql }),
      run: () => answer({ results: [], success: true, meta: {} }),
      all: () => answer({ results: [{ sql }], success: true, meta: {} }),
      raw: () => answer([[sql]]),
    }) as unknown as D1PreparedStatement;
  const db = {
    prepare: statement,
    batch: (stmts: D1PreparedStatement[]) => answer(stmts.map((s) => ({ results: [(s as unknown as { sql: string }).sql] }))),
    withSession: () => ({ prepare: statement, batch: db.batch, getBookmark: () => "0000-1" }),
  } as unknown as D1Database;
  return { db, calls };
}

const noWait = async () => {};

describe("retrying", () => {
  it("tries a read again after a transient error", async () => {
    const { db, calls } = flaky([LOST, "D1_ERROR: internal error; reference = x: storage caused object to be reset"]);
    const row = await retrying(db, noWait).prepare("SELECT 1").bind().first<{ sql: string }>();
    expect(row?.sql).toBe("SELECT 1");
    expect(calls.count).toBe(3);
  });

  it("gives up after three tries", async () => {
    const { db, calls } = flaky([LOST, LOST, LOST, LOST]);
    await expect(retrying(db, noWait).prepare("SELECT 1").all()).rejects.toThrow("Network connection lost");
    expect(calls.count).toBe(3);
  });

  it("does not retry a write, which may have committed", async () => {
    const { db, calls } = flaky([LOST]);
    await expect(retrying(db, noWait).prepare("UPDATE accounts SET plan = 'pro'").run()).rejects.toThrow(LOST);
    expect(calls.count).toBe(1);
  });

  it("does not retry a write behind a WITH", async () => {
    const { db, calls } = flaky([LOST]);
    await expect(retrying(db, noWait).prepare("WITH old AS (SELECT 1) DELETE FROM sessions").run()).rejects.toThrow(LOST);
    expect(calls.count).toBe(1);
  });

  it("retries a write marked idempotent", async () => {
    const { db, calls } = flaky([LOST]);
    const r = retrying(db, noWait);
    await idempotent(r.prepare("INSERT INTO t VALUES (?) ON CONFLICT DO NOTHING").bind(1)).run();
    expect(calls.count).toBe(2);
  });

  it("retries D1's generic internal error", async () => {
    const { db, calls } = flaky(["D1_ERROR: internal error; reference = e_x"]);
    await retrying(db, noWait).prepare("SELECT 1").first();
    expect(calls.count).toBe(2);
  });

  it("retries when the stream with D1's answer is cut off", async () => {
    const { db, calls } = flaky(["D1_ERROR: ReadableStream received over RPC disconnected prematurely."]);
    await retrying(db, noWait).prepare("SELECT 1").first();
    expect(calls.count).toBe(2);
  });

  it("leaves a statement of an unwrapped binding as it is", () => {
    const { db } = flaky([]);
    const s = db.prepare("SELECT 1");
    expect(idempotent(s)).toBe(s);
  });

  it("does not retry an error that is not transient", async () => {
    const { db, calls } = flaky(["D1_ERROR: no such table: nope", "D1 DB is overloaded. Too many requests queued."]);
    const wrapped = retrying(db, noWait);
    await expect(wrapped.prepare("SELECT * FROM nope").first()).rejects.toThrow("no such table");
    await expect(wrapped.prepare("SELECT 1").first()).rejects.toThrow("overloaded");
    expect(calls.count).toBe(2);
  });

  it("retries a batch only when every statement reads", async () => {
    const reads = flaky([LOST]);
    const r = retrying(reads.db, noWait);
    await r.batch([r.prepare("SELECT 1"), r.prepare("SELECT 2")]);
    expect(reads.calls.count).toBe(2);

    const mixed = flaky([LOST]);
    const m = retrying(mixed.db, noWait);
    await expect(m.batch([m.prepare("SELECT 1"), m.prepare("INSERT INTO t VALUES (1)")])).rejects.toThrow(LOST);
    expect(mixed.calls.count).toBe(1);
  });

  it("hands the batch the binding's own statements", async () => {
    const { db } = flaky([]);
    const r = retrying(db, noWait);
    const results = await r.batch([r.prepare("SELECT 1").bind(1)]);
    expect(results[0]?.results).toEqual(["SELECT 1"]);
  });

  it("retries in a session too, and keeps its bookmark", async () => {
    const { db, calls } = flaky([LOST]);
    const session = retrying(db, noWait).withSession("first-unconstrained");
    await session.prepare("SELECT 1").raw();
    expect(calls.count).toBe(2);
    expect(session.getBookmark()).toBe("0000-1");
  });

  it("waits longer before each try", async () => {
    const { db } = flaky([LOST, LOST]);
    const waits: number[] = [];
    await retrying(db, async (ms) => void waits.push(ms), () => 1).prepare("SELECT 1").first();
    expect(waits).toHaveLength(2);
    expect(waits[1]!).toBeGreaterThan(waits[0]!);
  });

  it("passes queries through to a real D1", async () => {
    const db = retrying(env.DB);
    const n = await db.prepare("SELECT ? + 1 AS n").bind(41).first<number>("n");
    expect(n).toBe(42);
    const [cols] = await db.prepare("SELECT 1 AS one").raw({ columnNames: true });
    expect(cols).toEqual(["one"]);
    const [a, b] = await db.batch([db.prepare("SELECT 1 AS v"), db.prepare("SELECT 2 AS v")]);
    expect([a?.results, b?.results]).toEqual([[{ v: 1 }], [{ v: 2 }]]);
    const session = db.withSession("first-primary");
    expect((await session.prepare("SELECT 3 AS v").first<{ v: number }>())?.v).toBe(3);
  });
});
