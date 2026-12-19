import type { Link } from "../lib/link";
import { closeSession, emptyLink, type InboxSession, type LinkEvent, type LinkState, openSession } from "../lib/model";
import { createBridge, IDLE_MS, WAIT_MS } from "./bridge";
import type { WatchSession, WatchSnapshot } from "./format";

// A link as the bridge sees it: its state, its events, what it was sent. Like
// the real one, `open` and `close` open and close the session in the state.
function fakeLink(state: Partial<LinkState> = {}) {
  let s: LinkState = { ...emptyLink(), ...state };
  const subs = new Set<() => void>();
  const events = new Set<(e: LinkEvent) => void>();
  const sent: Record<string, unknown>[] = [];
  const set = (next: LinkState) => {
    s = next;
    for (const fn of subs) fn();
  };
  const link = {
    getState: () => s,
    subscribe: (fn: () => void) => (subs.add(fn), () => subs.delete(fn)),
    subscribeEvents: (fn: (e: LinkEvent) => void) => (events.add(fn), () => events.delete(fn)),
    send: (m: Record<string, unknown>) => {
      sent.push(m);
      if (m.type === "open") set(openSession(s, String(m.session)));
      if (m.type === "close") set(closeSession(s));
    },
    close: jest.fn(),
  } as unknown as Link;
  return {
    link,
    sent,
    set: (patch: Partial<LinkState>) => set({ ...s, ...patch }),
    emit: (e: LinkEvent) => {
      for (const fn of events) fn(e);
    },
  };
}

const waiting: InboxSession = { id: "s1", title: "Fix the login redirect", status: "needs_input", updated: 1765899990, asks: { kind: "permission", text: "npm test", call: "t1" } };

const account = [
  { label: "studio-7f3a", name: "studio", online: true },
  { label: "macbook-22c1", name: "macbook", online: false },
];

function setup(state: Partial<LinkState> = { connected: true, host: "studio", inbox: [waiting] }, signedIn = true) {
  const f = fakeLink(state);
  // The link a pick dials: another computer's, with sessions of its own.
  const other = fakeLink({ connected: true, host: "macbook", inbox: [] });
  const posted: (WatchSnapshot | WatchSession)[] = [];
  let picked = account[0];
  const dial = jest.fn(async () => (signedIn ? { link: picked === account[0] ? f.link : other.link, computer: picked.name, label: picked.label } : null));
  const computers = jest.fn(async (): Promise<typeof account | null> => (signedIn ? account : null));
  const pick = jest.fn(async (label: string) => {
    const found = account.find((c) => c.label === label);
    if (found) picked = found;
    return !!found;
  });
  const bridge = createBridge({ dial, computers, pick, post: (m) => posted.push(m) });
  const snapshots = () => posted.filter((m): m is WatchSnapshot => "sessions" in m);
  const sessions = () => posted.filter((m): m is WatchSession => "entries" in m);
  return { f, other, bridge, dial, computers, pick, posted, snapshots, sessions };
}

beforeEach(() => jest.useFakeTimers({ now: 1765900000_000 }));
afterEach(() => jest.useRealTimers());

describe("list", () => {
  it("opens the watch's link and sends the computer's sessions", async () => {
    const t = setup();
    expect(await t.bridge.command({ v: 1, do: "list" })).toEqual({ ok: true });
    expect(t.dial).toHaveBeenCalledTimes(1);
    expect(t.snapshots()).toEqual([
      { v: 1, at: 1765900000, computer: "studio", label: "studio-7f3a", online: true, sessions: [{ id: "s1", title: "Fix the login redirect", status: "needs_input", updated: 1765899990, asks: "Run: npm test", call: "t1" }] },
    ]);
  });

  it("sends the empty snapshot when the phone is signed out", async () => {
    const t = setup(undefined, false);
    expect(await t.bridge.command({ v: 1, do: "list" })).toEqual({ ok: true });
    expect(t.snapshots()).toEqual([{ v: 1, at: 1765900000, computer: null, online: false, sessions: [] }]);
  });

  it("sends a change at most once a second, and the last one always", async () => {
    const t = setup();
    await t.bridge.command({ v: 1, do: "list" });
    t.f.set({ inbox: [{ ...waiting, title: "A" }] });
    t.f.set({ inbox: [{ ...waiting, title: "B" }] });
    expect(t.snapshots()).toHaveLength(1);
    await jest.advanceTimersByTimeAsync(1000);
    expect(t.snapshots().map((s) => s.sessions[0]?.title)).toEqual(["Fix the login redirect", "B"]);
  });

  it("sends nothing while the sessions stay as they were, such as an open session's words streaming in", async () => {
    const t = setup();
    await t.bridge.command({ v: 1, do: "list" });
    await jest.advanceTimersByTimeAsync(5000);
    t.f.set({ usage: null, waking: false });
    await jest.advanceTimersByTimeAsync(2000);
    expect(t.snapshots()).toHaveLength(1);
  });

  it("sends the list again when the watch asks, changed or not", async () => {
    const t = setup();
    await t.bridge.command({ v: 1, do: "list" });
    await jest.advanceTimersByTimeAsync(1000);
    await t.bridge.command({ v: 1, do: "list" });
    expect(t.snapshots()).toHaveLength(2);
  });

  it("names the command it answers when the watch gave it a name", async () => {
    const t = setup();
    expect(await t.bridge.command({ v: 1, do: "list", rid: "r7" })).toEqual({ ok: true, rid: "r7" });
  });

  it("asks a watch of another version for an update, and refuses what is no command", async () => {
    const t = setup();
    expect(await t.bridge.command({ v: 2, do: "list", rid: "r1" })).toEqual({ ok: false, why: "update", rid: "r1" });
    expect(await t.bridge.command({ v: 1, do: "explode" })).toEqual({ ok: false, why: "bad" });
    expect(t.dial).not.toHaveBeenCalled();
  });
});

describe("the watch's link", () => {
  it("is shared by the commands and let go a minute after the last one", async () => {
    const t = setup();
    await t.bridge.command({ v: 1, do: "list" });
    await jest.advanceTimersByTimeAsync(IDLE_MS - 1000);
    await t.bridge.command({ v: 1, do: "list" });
    expect(t.dial).toHaveBeenCalledTimes(1);
    await jest.advanceTimersByTimeAsync(IDLE_MS - 1000);
    expect(t.f.link.close).not.toHaveBeenCalled();
    await jest.advanceTimersByTimeAsync(1000);
    expect(t.f.link.close).toHaveBeenCalledTimes(1);
    t.f.set({ inbox: [] });
    await jest.advanceTimersByTimeAsync(2000);
    expect(t.snapshots()).toHaveLength(2);
  });

  it("is dialed once when two commands come together", async () => {
    const t = setup();
    await Promise.all([t.bridge.command({ v: 1, do: "list" }), t.bridge.command({ v: 1, do: "list" })]);
    expect(t.dial).toHaveBeenCalledTimes(1);
  });

  it("is closed on sign-out, and the watch is erased", async () => {
    const t = setup();
    await t.bridge.command({ v: 1, do: "list" });
    t.bridge.signedOut();
    expect(t.f.link.close).toHaveBeenCalledTimes(1);
    expect(t.snapshots().at(-1)).toEqual({ v: 1, at: 1765900000, computer: null, online: false, sessions: [] });
  });
});

describe("open and close", () => {
  it("opens the session on the watch's link and sends it once the computer has", async () => {
    const t = setup();
    const reply = t.bridge.command({ v: 1, do: "open", id: "s1" });
    await jest.advanceTimersByTimeAsync(0);
    expect(t.f.sent).toEqual([{ type: "open", session: "s1" }]);
    const s = t.f.link.getState().session!;
    t.f.set({ session: { ...s, loaded: true, entries: [{ type: "agent", text: "Done." }] } });
    expect(await reply).toEqual({ ok: true });
    expect(t.sessions().at(-1)).toMatchObject({ id: "s1", entries: [{ n: 0, kind: "agent", text: "Done." }] });
  });

  it("keeps sending the open session as it changes", async () => {
    const t = setup();
    const reply = t.bridge.command({ v: 1, do: "open", id: "s1" });
    await jest.advanceTimersByTimeAsync(0);
    const s = t.f.link.getState().session!;
    t.f.set({ session: { ...s, loaded: true } });
    await reply;
    await jest.advanceTimersByTimeAsync(1000);
    t.f.set({ session: { ...s, loaded: true, status: "working" } });
    await jest.advanceTimersByTimeAsync(1000);
    expect(t.sessions().at(-1)?.status).toBe("working");
  });

  it("says a session the computer does not have is gone", async () => {
    const t = setup();
    const reply = t.bridge.command({ v: 1, do: "open", id: "nope" });
    await jest.advanceTimersByTimeAsync(0);
    t.f.set({ session: { ...t.f.link.getState().session!, gone: true } });
    expect(await reply).toEqual({ ok: false, why: "gone" });
  });

  it("says offline when the computer does not send it in time", async () => {
    const t = setup({ connected: false, inbox: [] });
    const reply = t.bridge.command({ v: 1, do: "open", id: "s1" });
    await jest.advanceTimersByTimeAsync(WAIT_MS);
    expect(await reply).toEqual({ ok: false, why: "offline" });
  });

  it("closes it, and sends no more of it", async () => {
    const t = setup();
    const reply = t.bridge.command({ v: 1, do: "open", id: "s1" });
    await jest.advanceTimersByTimeAsync(0);
    t.f.set({ session: { ...t.f.link.getState().session!, loaded: true } });
    await reply;
    expect(await t.bridge.command({ v: 1, do: "close", id: "s1" })).toEqual({ ok: true });
    expect(t.f.sent.at(-1)).toEqual({ type: "close" });
    const before = t.sessions().length;
    await jest.advanceTimersByTimeAsync(2000);
    expect(t.sessions()).toHaveLength(before);
  });
});

describe("send, answer and stop", () => {
  it("sends a prompt to the session", async () => {
    const t = setup();
    expect(await t.bridge.command({ v: 1, do: "send", id: "s1", text: "Run the linter too" })).toEqual({ ok: true });
    expect(t.f.sent).toEqual([{ type: "send", session: "s1", text: "Run the linter too" }]);
  });

  it("sends a prompt once the computer is back, or says offline", async () => {
    const t = setup({ connected: false, inbox: [] });
    const later = t.bridge.command({ v: 1, do: "send", id: "s1", text: "a" });
    t.f.set({ connected: true });
    expect(await later).toEqual({ ok: true });
    t.f.set({ connected: false });
    const never = t.bridge.command({ v: 1, do: "send", id: "s1", text: "b" });
    await jest.advanceTimersByTimeAsync(WAIT_MS);
    expect(await never).toEqual({ ok: false, why: "offline" });
    expect(t.f.sent).toEqual([{ type: "send", session: "s1", text: "a" }]);
  });

  it("answers a permission with the option tapped", async () => {
    const t = setup();
    const reply = t.bridge.command({ v: 1, do: "answer", id: "s1", call: "t1", option: "yes" });
    await jest.advanceTimersByTimeAsync(0);
    expect(t.f.sent).toEqual([{ type: "permission", session: "s1", option: "yes", call: "t1" }]);
    t.f.set({ inbox: [{ ...waiting, status: "working", asks: undefined }] });
    expect(await reply).toEqual({ ok: true });
  });

  it("answers a question with the words said", async () => {
    const t = setup({ connected: true, host: "studio", inbox: [{ ...waiting, asks: { kind: "question", text: "Which?", call: "q1" } }] });
    const reply = t.bridge.command({ v: 1, do: "answer", id: "s1", call: "q1", text: "staging" });
    await jest.advanceTimersByTimeAsync(0);
    expect(t.f.sent).toEqual([{ type: "answer", session: "s1", answers: ["staging"], call: "q1" }]);
    await jest.advanceTimersByTimeAsync(5000);
    expect(await reply).toEqual({ ok: true });
  });

  it("says taken when it was answered elsewhere first", async () => {
    const t = setup({ connected: true, host: "studio", inbox: [{ ...waiting, asks: undefined, status: "working" }] });
    expect(await t.bridge.command({ v: 1, do: "answer", id: "s1", call: "t1", option: "yes" })).toEqual({ ok: false, why: "taken" });
    expect(t.f.sent).toEqual([]);
  });

  it("stops the turn and keeps the queue, as Stop on the phone does", async () => {
    const t = setup();
    expect(await t.bridge.command({ v: 1, do: "stop", id: "s1" })).toEqual({ ok: true });
    expect(t.f.sent).toEqual([{ type: "cancel", session: "s1", keep_queue: true }]);
  });
});

const asked = { tool_call_id: "t1", title: "Bash: npm test", options: [{ id: "always", name: "Always allow", kind: "allow_always" }, { id: "yes", name: "Allow", kind: "allow_once" }, { id: "no", name: "Deny", kind: "reject_once" }] };

describe("answer from the list", () => {
  /** The computer sends the session the bridge opened, waiting on `permission`. */
  const load = (t: ReturnType<typeof setup>, permission: unknown) => t.f.set({ session: { ...t.f.link.getState().session!, loaded: true, permission } });

  it("opens the session to learn its options, allows once, and closes it again", async () => {
    const t = setup();
    const reply = t.bridge.command({ v: 1, do: "answer", id: "s1", call: "t1", choice: "allow" });
    await jest.advanceTimersByTimeAsync(0);
    expect(t.f.sent).toEqual([{ type: "open", session: "s1" }]);
    load(t, asked);
    await jest.advanceTimersByTimeAsync(0);
    expect(t.f.sent).toEqual([{ type: "open", session: "s1" }, { type: "close" }, { type: "permission", session: "s1", option: "yes", call: "t1" }]);
    t.f.set({ inbox: [{ ...waiting, status: "working", asks: undefined }] });
    expect(await reply).toEqual({ ok: true });
  });

  it("denies with the option that rejects once", async () => {
    const t = setup();
    const reply = t.bridge.command({ v: 1, do: "answer", id: "s1", call: "t1", choice: "deny" });
    await jest.advanceTimersByTimeAsync(0);
    load(t, asked);
    await jest.advanceTimersByTimeAsync(0);
    expect(t.f.sent.at(-1)).toEqual({ type: "permission", session: "s1", option: "no", call: "t1" });
    await jest.advanceTimersByTimeAsync(5000);
    expect(await reply).toEqual({ ok: true });
  });

  it("says taken when the session waits on another request by then, and sends no answer", async () => {
    const t = setup();
    const reply = t.bridge.command({ v: 1, do: "answer", id: "s1", call: "t1", choice: "allow" });
    await jest.advanceTimersByTimeAsync(0);
    load(t, { ...asked, tool_call_id: "t2" });
    expect(await reply).toEqual({ ok: false, why: "taken" });
    expect(t.f.sent.some((m) => m.type === "permission")).toBe(false);
  });

  it("says taken when the request has no option that does it once", async () => {
    const t = setup();
    const reply = t.bridge.command({ v: 1, do: "answer", id: "s1", call: "t1", choice: "deny" });
    await jest.advanceTimersByTimeAsync(0);
    load(t, { ...asked, options: asked.options.slice(0, 2) });
    expect(await reply).toEqual({ ok: false, why: "taken" });
  });

  it("leaves the session open when the watch has it open", async () => {
    const t = setup();
    const opening = t.bridge.command({ v: 1, do: "open", id: "s1" });
    await jest.advanceTimersByTimeAsync(0);
    load(t, asked);
    await opening;
    const reply = t.bridge.command({ v: 1, do: "answer", id: "s1", call: "t1", choice: "allow" });
    await jest.advanceTimersByTimeAsync(5000);
    expect(await reply).toEqual({ ok: true });
    expect(t.f.sent.some((m) => m.type === "close")).toBe(false);
  });

  it("says offline when the computer never sends the session", async () => {
    const t = setup();
    const reply = t.bridge.command({ v: 1, do: "answer", id: "s1", call: "t1", choice: "allow" });
    await jest.advanceTimersByTimeAsync(WAIT_MS);
    expect(await reply).toEqual({ ok: false, why: "offline" });
  });
});

describe("start", () => {
  it("starts a session in the place with the words, and says which one it is", async () => {
    const t = setup();
    const reply = t.bridge.command({ v: 1, do: "start", env: "/w/web", text: "Fix the flaky test" });
    await jest.advanceTimersByTimeAsync(0);
    expect(t.f.sent).toEqual([{ type: "start", env: "/w/web", text: "Fix the flaky test" }]);
    t.f.emit({ type: "started", id: "s9" });
    expect(await reply).toEqual({ ok: true, id: "s9" });
  });

  it("says offline when the computer does not start it in time", async () => {
    const t = setup();
    const reply = t.bridge.command({ v: 1, do: "start", env: "/w/web", text: "hi" });
    await jest.advanceTimersByTimeAsync(WAIT_MS);
    expect(await reply).toEqual({ ok: false, why: "offline" });
  });
});

describe("computers and pick", () => {
  it("sends the account's computers with the list once the watch asks", async () => {
    const t = setup();
    await t.bridge.command({ v: 1, do: "list" });
    expect(t.snapshots().at(-1)).not.toHaveProperty("computers");
    expect(await t.bridge.command({ v: 1, do: "computers" })).toEqual({ ok: true });
    await jest.advanceTimersByTimeAsync(1000);
    expect(t.snapshots().at(-1)?.computers).toEqual(account);
  });

  it("says offline when the account can't be asked", async () => {
    const t = setup();
    t.computers.mockResolvedValueOnce(null);
    expect(await t.bridge.command({ v: 1, do: "computers" })).toEqual({ ok: false, why: "offline" });
  });

  it("picks another computer: the old link goes and the list is the new one's", async () => {
    const t = setup();
    await t.bridge.command({ v: 1, do: "computers" });
    expect(await t.bridge.command({ v: 1, do: "pick", label: "macbook-22c1" })).toEqual({ ok: true });
    expect(t.pick).toHaveBeenCalledWith("macbook-22c1");
    expect(t.f.link.close).toHaveBeenCalledTimes(1);
    await jest.advanceTimersByTimeAsync(1000);
    expect(t.snapshots().at(-1)).toEqual({ v: 1, at: 1765900001, computer: "macbook", label: "macbook-22c1", online: true, sessions: [], computers: account });
  });

  it("says gone for a computer the account does not have, and keeps the link", async () => {
    const t = setup();
    await t.bridge.command({ v: 1, do: "list" });
    expect(await t.bridge.command({ v: 1, do: "pick", label: "nope" })).toEqual({ ok: false, why: "gone" });
    expect(t.f.link.close).not.toHaveBeenCalled();
  });

  it("forgets the computers on sign-out", async () => {
    const t = setup();
    await t.bridge.command({ v: 1, do: "computers" });
    t.bridge.signedOut();
    await t.bridge.command({ v: 1, do: "list" });
    await jest.advanceTimersByTimeAsync(1000);
    expect(t.snapshots().at(-1)).not.toHaveProperty("computers");
  });
});

describe("commandText", () => {
  it("reads the command from the text the watch sent and answers as text", async () => {
    const t = setup();
    expect(JSON.parse(await t.bridge.commandText('{"v":1,"do":"list","rid":"r2"}'))).toEqual({ ok: true, rid: "r2" });
  });

  it("answers bad to text that is not JSON", async () => {
    const t = setup();
    expect(JSON.parse(await t.bridge.commandText("{nope"))).toEqual({ ok: false, why: "bad" });
  });
});
