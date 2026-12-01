import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Link } from "./link";
import { emptyLink, type InboxSession, type LinkEvent, type LinkState } from "./model";
import { isNoticeReply, replyFromNotice } from "./reply";

// The little of a link an answer uses: its state, its events, what it sent.
function fakeLink(state: Partial<LinkState> = {}) {
  let s: LinkState = { ...emptyLink(), ...state };
  const subs = new Set<() => void>();
  const events = new Set<(e: LinkEvent) => void>();
  const sent: unknown[] = [];
  const link = {
    getState: () => s,
    subscribe: (fn: () => void) => (subs.add(fn), () => subs.delete(fn)),
    subscribeEvents: (fn: (e: LinkEvent) => void) => (events.add(fn), () => events.delete(fn)),
    send: (m: unknown) => sent.push(m),
  } as unknown as Link;
  return {
    link,
    sent,
    set(patch: Partial<LinkState>) {
      s = { ...s, ...patch };
      for (const fn of subs) fn();
    },
    emit(e: LinkEvent) {
      for (const fn of events) fn(e);
    },
  };
}

const waiting = (call: string): InboxSession => ({ id: "s1", status: "needs_input", asks: { kind: "permission", text: "Bash", call } });
const allow = { session: "s1", call: "c1", option: "allow" };

describe("isNoticeReply", () => {
  it("takes an option or an answer, never both or neither", () => {
    expect(isNoticeReply(allow)).toBe(true);
    expect(isNoticeReply({ session: "s1", call: "c1", answer: "Yes" })).toBe(true);
    expect(isNoticeReply({ session: "s1", call: "c1" })).toBe(false);
    expect(isNoticeReply({ session: "s1", call: "c1", option: "a", answer: "b" })).toBe(false);
    expect(isNoticeReply({ session: "s1", call: "", option: "a" })).toBe(false);
    expect(isNoticeReply(null)).toBe(false);
  });
});

describe("replyFromNotice", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("sends the option with its request once the inbox shows it waits", async () => {
    const f = fakeLink();
    const out = replyFromNotice(f.link, allow);
    expect(f.sent).toEqual([]);
    f.set({ connected: true, inbox: [waiting("c1")] });
    await vi.advanceTimersByTimeAsync(0);
    expect(f.sent).toEqual([{ type: "permission", session: "s1", option: "allow", call: "c1" }]);
    f.set({ inbox: [{ id: "s1", status: "working" }] });
    expect(await out).toBe("done");
  });

  it("sends a question's answer as its only answer", async () => {
    const f = fakeLink({ connected: true, inbox: [waiting("c2")] });
    const out = replyFromNotice(f.link, { session: "s1", call: "c2", answer: "Yes" });
    await vi.advanceTimersByTimeAsync(0);
    expect(f.sent).toEqual([{ type: "answer", session: "s1", answers: ["Yes"], call: "c2" }]);
    await vi.advanceTimersByTimeAsync(5000);
    expect(await out).toBe("done");
  });

  it("sends nothing when the session asks another request or nothing", async () => {
    const f = fakeLink({ connected: true, inbox: [waiting("c9")] });
    expect(await replyFromNotice(f.link, allow)).toBe("answered");
    const idle = fakeLink({ connected: true, inbox: [{ id: "s1", status: "idle" }] });
    expect(await replyFromNotice(idle.link, allow)).toBe("answered");
    expect(f.sent).toEqual([]);
    expect(idle.sent).toEqual([]);
  });

  it("says it was answered when the computer refuses it as too late", async () => {
    const f = fakeLink({ connected: true, inbox: [waiting("c1")] });
    const out = replyFromNotice(f.link, allow);
    await vi.advanceTimersByTimeAsync(0);
    f.emit({ type: "error", message: "That was already answered" });
    expect(await out).toBe("answered");
  });

  it("does not say it went when the link drops before the computer took it", async () => {
    const f = fakeLink({ connected: true, inbox: [waiting("c1")] });
    const out = replyFromNotice(f.link, allow);
    await vi.advanceTimersByTimeAsync(0);
    expect(f.sent.length).toBe(1);
    f.set({ connected: false });
    expect(await out).toBe("offline");
  });

  it("gives up when the computer never comes", async () => {
    const f = fakeLink();
    const out = replyFromNotice(f.link, allow, 1000);
    await vi.advanceTimersByTimeAsync(1000);
    expect(await out).toBe("offline");
    expect(f.sent).toEqual([]);
  });
});
