import type { InboxSession } from "./model";
import { asRow, captainOf, folded, leads, workersLine, workersOf } from "./swarm";

const s = (id: string, status: InboxSession["status"], opener?: string, over: Partial<InboxSession> = {}): InboxSession => ({ id, status, opener, ...over });
const ids = (rows: InboxSession[]) => rows.map((r) => r.id);

// A captain with a worker that started a worker of its own, beside a session of no swarm.
const inbox = [s("w2", "working", "w1"), s("w1", "idle", "captain"), s("plain", "idle"), s("captain", "working", undefined, { captain: true })];

describe("a swarm in the inbox", () => {
  it("folds a captain's workers, and theirs, under the captain's row", () => {
    const { rows, swarms } = folded(inbox);
    expect(ids(rows)).toEqual(["plain", "captain"]);
    expect(ids(swarms.get("captain")!.workers)).toEqual(["w2", "w1"]);
    expect([...swarms.keys()]).toEqual(["captain"]);
  });

  it("leaves a worker that asks a row of its own, counted under its captain too", () => {
    const { rows, swarms } = folded([s("w1", "needs_input", "c"), s("w2", "error", "c"), s("c", "working")]);
    expect(ids(rows)).toEqual(["w1", "c"]);
    expect(ids(swarms.get("c")!.workers)).toEqual(["w1", "w2"]);
  });

  it("shows a resting captain as working until its workers have finished", () => {
    const state = (...workers: InboxSession["status"][]) => {
      const list = [s("c", "idle"), ...workers.map((status, i) => s(`w${i}`, status, "c"))];
      return folded(list).swarms.get("c")!.status;
    };
    expect(state("working", "idle")).toBe("working");
    expect(state("needs_input")).toBe("working");
    expect(state("idle", "error")).toBe("idle");
    // What the captain itself says wins: it asks, or it failed.
    expect(folded([s("c", "needs_input"), s("w", "working", "c")]).swarms.get("c")!.status).toBe("needs_input");
    expect(folded([s("c", "error"), s("w", "working", "c")]).swarms.get("c")!.status).toBe("error");
  });

  it("leaves a session alone whose opener is gone, archived, or itself", () => {
    expect(ids(folded([s("w", "idle", "gone")]).rows)).toEqual(["w"]);
    expect(ids(folded([s("w", "idle", "w")]).rows)).toEqual(["w"]);
    const archived = folded([s("w", "idle", "c"), s("c", "idle", undefined, { settled: true })]);
    expect(ids(archived.rows)).toEqual(["w"]);
    expect(archived.swarms.size).toBe(0);
    // An archived worker is in no list and in no count.
    const one = folded([s("w", "idle", "c", { settled: true }), s("c", "idle")]);
    expect(ids(one.rows)).toEqual(["c"]);
    expect(one.swarms.size).toBe(0);
  });

  it("cuts a loop of openers at its first session, as the computer does", () => {
    const { rows, swarms } = folded([s("a", "idle", "b"), s("b", "idle", "a")]);
    expect(ids(rows)).toEqual(["a"]);
    expect(ids(swarms.get("a")!.workers)).toEqual(["b"]);
  });

  it("names a worker's captain and a session's workers", () => {
    expect(captainOf(inbox, "w2")?.id).toBe("captain");
    expect(captainOf(inbox, "w1")?.id).toBe("captain");
    expect(captainOf(inbox, "captain")).toBeUndefined();
    expect(captainOf(inbox, "plain")).toBeUndefined();
    expect(captainOf(inbox, "nobody")).toBeUndefined();
    expect(ids(workersOf(inbox, "captain"))).toEqual(["w2", "w1"]);
    // A worker that started one lists its own.
    expect(ids(workersOf(inbox, "w1"))).toEqual(["w2"]);
    expect(workersOf(inbox, "plain")).toEqual([]);
  });

  it("counts a captain in its swarm's state, and leaves the session as it is", () => {
    const captain = s("c", "idle");
    const swarm = folded([captain, s("w", "working", "c")]).swarms.get("c");
    expect(asRow(captain, swarm).status).toBe("working");
    expect(captain.status).toBe("idle");
    expect(asRow(captain)).toBe(captain);
  });

  it("knows a captain by its workers, or by being told to lead", () => {
    expect(leads(s("c", "idle"), folded(inbox).swarms.get("captain"))).toBe(true);
    expect(leads(s("c", "idle", undefined, { captain: true }))).toBe(true);
    expect(leads(s("c", "idle"))).toBe(false);
  });

  it("says how many workers a captain has and what they are at", () => {
    const of = (...workers: InboxSession["status"][]) => workersLine(workers.map((status) => ({ status })));
    expect(of("idle")).toBe("1 worker");
    expect(of("idle", "idle")).toBe("2 workers");
    expect(of("needs_input", "working", "working", "error", "idle", "idle")).toBe("6 workers · 1 needs you · 2 working · 1 failed");
    expect(of("needs_input", "needs_input")).toBe("2 workers · 2 need you");
  });
});
