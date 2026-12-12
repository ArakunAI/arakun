/**
 * @jest-environment ./src/lib/page-environment.js
 */
// The page's localStorage and document, which the link reads.
import { act, renderHook } from "@testing-library/react-native";
import { createElement, type ReactNode } from "react";
import type { RelayHandlers } from "./globals";
import { createLink, type Link, LinkContext, type LinkEvent, LOCAL_OPEN_MS, LOCAL_PING_MS, LOCAL_SILENT_MS, useLink, WAKE_MS, type WakeAnswer } from "./link";
import type { SealedHandlers, SealedOptions } from "./sealed";
import { PIN_KEY, TOKEN_KEY } from "./token";

// The sealed socket, doing only what the test says: open, a message, a drop.
class FakeSealed {
  static all: FakeSealed[] = [];
  sent: any[] = [];
  closed = false;
  ready = false;
  fetch = jest.fn((path: string, init?: object): Promise<Response> => fetchMe(path, init) as Promise<Response>);
  constructor(
    readonly opts: SealedOptions,
    readonly h: SealedHandlers,
  ) {
    FakeSealed.all.push(this);
  }
  send(obj: unknown) {
    if (this.ready && !this.closed) this.sent.push(obj);
  }
  // The page hanging up hears nothing more, as with the real one.
  close() {
    this.closed = true;
  }
  open(label = "abcdefghij234567") {
    this.ready = true;
    this.h.onopen({ type: "welcome", id: "p1", host: "mbp" }, label);
  }
  say(msg: object) {
    this.h.onmessage(msg);
  }
  end(kind: "refused" | "untrusted" | "gone", detail = "") {
    if (this.closed) return;
    this.closed = true;
    this.h.onclose({ kind, detail });
  }
}

const last = () => FakeSealed.all[FakeSealed.all.length - 1];
const flush = () => jest.advanceTimersByTimeAsync(0);

function setVisibility(v: "visible" | "hidden") {
  Object.defineProperty(document, "visibilityState", { configurable: true, get: () => v });
  document.dispatchEvent(new Event("visibilitychange"));
}

let fetchMe: (path: string, init?: object) => Promise<Response>;
let link: Link | null = null;

function local(): Link {
  link = createLink({ mode: "local", openSealedImpl: ((opts: SealedOptions, h: SealedHandlers) => new FakeSealed(opts, h)) as any });
  return link;
}

// Opens a local link up to a sealed socket the computer took.
async function linkedLocal(): Promise<{ link: Link; ws: FakeSealed }> {
  const l = local();
  await flush();
  const ws = last();
  ws.open();
  await flush();
  return { link: l, ws };
}

beforeEach(() => {
  jest.useFakeTimers();
  FakeSealed.all = [];
  localStorage.setItem(TOKEN_KEY, "tok");
  fetchMe = jest.fn(async () => new Response(JSON.stringify({ id: "p1", host: "mbp", push_key: "k" }), { status: 200 }));
  setVisibility("visible");
});

afterEach(() => {
  link?.close();
  link = null;
  localStorage.clear();
  delete (globalThis as any).RELAY;
  jest.useRealTimers();
});

describe("local link", () => {
  it("brings the token inside the sealed socket, then asks /me there", async () => {
    const { link: l, ws } = await linkedLocal();
    expect(ws.opts.greeting).toEqual({ auth: { token: "tok" } });
    expect(ws.fetch).toHaveBeenCalledWith("/me", {});
    expect(l.getState()).toMatchObject({ connected: true, host: "mbp", pushKey: "k" });
  });

  it("checks the key it was paired with, and keeps the first one it meets", async () => {
    // Paired before the socket was sealed: no key yet, so the one that answers stays.
    await linkedLocal();
    expect(FakeSealed.all[0].opts.label).toBe("");
    expect(localStorage.getItem(PIN_KEY)).toBe("abcdefghij234567");
    link?.close();
    await linkedLocal();
    expect(last().opts.label).toBe("abcdefghij234567");
  });

  it("pings, and with no word for 40 s closes the socket and reconnects", async () => {
    const { link: l, ws } = await linkedLocal();
    await jest.advanceTimersByTimeAsync(LOCAL_PING_MS);
    expect(ws.sent).toContainEqual({ type: "ping" });
    await jest.advanceTimersByTimeAsync(LOCAL_SILENT_MS);
    expect(ws.closed).toBe(true);
    expect(l.getState().connected).toBe(false);
    await jest.advanceTimersByTimeAsync(500);
    expect(FakeSealed.all.length).toBe(2);
  });

  it("a pong keeps it open", async () => {
    const { ws } = await linkedLocal();
    for (let i = 0; i < 5; i++) {
      await jest.advanceTimersByTimeAsync(LOCAL_PING_MS);
      ws.say({ type: "pong" });
    }
    expect(ws.closed).toBe(false);
  });

  it("gives up on a socket that does not open in time", async () => {
    local();
    await flush();
    await jest.advanceTimersByTimeAsync(LOCAL_OPEN_MS);
    expect(last().closed).toBe(true);
    await jest.advanceTimersByTimeAsync(500);
    expect(FakeSealed.all.length).toBe(2);
  });

  it("waits longer after each failure", async () => {
    local();
    await flush();
    last().end("gone");
    expect(FakeSealed.all.length).toBe(1);
    await jest.advanceTimersByTimeAsync(500);
    expect(FakeSealed.all.length).toBe(2);
    last().end("gone");
    await jest.advanceTimersByTimeAsync(500);
    expect(FakeSealed.all.length).toBe(2);
    await jest.advanceTimersByTimeAsync(500);
    expect(FakeSealed.all.length).toBe(3);
  });

  it("a refused token is forgotten and says so", async () => {
    localStorage.setItem(PIN_KEY, "abcdefghij234567");
    const events: LinkEvent[] = [];
    local().subscribeEvents((e) => events.push(e));
    await flush();
    last().end("refused", "unpaired");
    expect(events).toContainEqual({ type: "unpaired", message: "This phone is no longer paired. Pair it again from Arakun." });
    expect(localStorage.getItem(TOKEN_KEY)).toBeNull();
    expect(localStorage.getItem(PIN_KEY)).toBeNull();
    await jest.advanceTimersByTimeAsync(10_000);
    expect(FakeSealed.all.length).toBe(1);
  });

  it("a computer with another key keeps the token from it and says so", async () => {
    localStorage.setItem(PIN_KEY, "abcdefghij234567");
    const events: LinkEvent[] = [];
    local().subscribeEvents((e) => events.push(e));
    await flush();
    last().end("untrusted", "bad hello: label");
    expect(events[0]).toMatchObject({ type: "unpaired" });
    expect((events[0] as { message: string }).message).toContain("bad hello: label");
    expect(localStorage.getItem(TOKEN_KEY)).toBe("tok");
    await jest.advanceTimersByTimeAsync(10_000);
    expect(FakeSealed.all.length).toBe(1);
  });

  it("with no token it asks to pair", async () => {
    localStorage.clear();
    const events: LinkEvent[] = [];
    local().subscribeEvents((e) => events.push(e));
    await flush();
    expect(events).toContainEqual({ type: "unpaired", message: "" });
    expect(FakeSealed.all.length).toBe(0);
  });

  it("fetch goes inside the sealed socket", async () => {
    const { link: l, ws } = await linkedLocal();
    await l.fetch("/phone", { method: "POST" });
    expect(ws.fetch).toHaveBeenCalledWith("/phone", { method: "POST", body: undefined });
  });
});

describe("visibility", () => {
  it("visible tells the computer and goes now when a retry waits", async () => {
    const { ws } = await linkedLocal();
    setVisibility("visible");
    expect(ws.sent).toContainEqual({ type: "visible", visible: true });

    ws.end("gone");
    await flush();
    const opened = FakeSealed.all.length;
    setVisibility("visible");
    await flush();
    expect(FakeSealed.all.length).toBe(opened + 1);
  });

  it("hidden tells the computer", async () => {
    const { ws } = await linkedLocal();
    setVisibility("hidden");
    expect(ws.sent).toContainEqual({ type: "visible", visible: false });
  });

  it("a link made while hidden says so once it is up", async () => {
    setVisibility("hidden");
    const { ws } = await linkedLocal();
    expect(ws.sent).toContainEqual({ type: "visible", visible: false });
  });
});

describe("messages", () => {
  beforeEach(() => {
    (globalThis as any).RELAY = {
      noticeOutcome: (pending: string, msg: { type?: string }) => (pending && msg.type === "error" ? "elsewhere" : "unrelated"),
      noticeElsewhere: () => "That notification is from another computer.",
    };
  });

  it("reduces into the state and tells subscribers", async () => {
    const { link: l, ws } = await linkedLocal();
    const seen = jest.fn();
    l.subscribe(seen);
    ws.say({ type: "inbox", host: "mbp", sessions: [{ id: "s1", title: "T" }], places: [] });
    expect(seen).toHaveBeenCalled();
    expect(l.getState().inbox).toEqual([{ id: "s1", title: "T" }]);
  });

  it("open sends and starts the session; linked opens it again", async () => {
    const { link: l, ws } = await linkedLocal();
    l.send({ type: "open", session: "s1" });
    expect(ws.sent).toContainEqual({ type: "open", session: "s1", append: true });
    expect(l.getState().session).toMatchObject({ id: "s1", entries: [] });
    ws.say({ type: "entries", id: "s1", from: 0, count: 1, entries: [{ n: 0 }] });
    ws.end("gone");
    await jest.advanceTimersByTimeAsync(500);
    last().open();
    await flush();
    expect(last().sent).toContainEqual({ type: "open", session: "s1", append: true });
    expect(l.getState().session!.entries).toEqual([{ n: 0 }]);
  });

  it("a session from a notification that this computer lacks is dropped", async () => {
    const { link: l, ws } = await linkedLocal();
    const events: LinkEvent[] = [];
    l.subscribeEvents((e) => events.push(e));
    l.send({ type: "open", session: "s9" });
    l.watchNotice("s9");
    ws.say({ type: "error", message: "no such session" });
    expect(l.getState().session).toBeNull();
    expect(events).toEqual([
      { type: "session-elsewhere", id: "s9" },
      { type: "toast", text: "That notification is from another computer." },
    ]);
  });

  it("says whether an answer from a notice reached its request", async () => {
    const { link: l, ws } = await linkedLocal();
    const events: LinkEvent[] = [];
    l.subscribeEvents((e) => events.push(e));
    ws.say({ type: "answered", id: "s1", tool_call_id: "t1", ok: false });
    expect(events).toEqual([{ type: "answered", id: "s1", tool_call_id: "t1", ok: false }]);
  });

  it("an error is a toast", async () => {
    const { link: l, ws } = await linkedLocal();
    const events: LinkEvent[] = [];
    l.subscribeEvents((e) => events.push(e));
    ws.say({ type: "error", message: "nope" });
    expect(events).toEqual([
      { type: "error", message: "nope" },
      { type: "toast", text: "nope" },
    ]);
  });

  it("an open refused before the session came is no toast: the screen says it", async () => {
    const { link: l, ws } = await linkedLocal();
    const events: LinkEvent[] = [];
    l.subscribeEvents((e) => events.push(e));
    l.send({ type: "open", session: "s1" });
    ws.say({ type: "error", message: "that session is gone" });
    expect(events).toEqual([]);
    expect(l.getState().session?.gone).toBe(true);
  });

  it("started opens the session and says so", async () => {
    const { link: l, ws } = await linkedLocal();
    const events: LinkEvent[] = [];
    l.subscribeEvents((e) => events.push(e));
    ws.say({ type: "started", id: "s5" });
    expect(l.getState().session).toMatchObject({ id: "s5" });
    expect(ws.sent).toContainEqual({ type: "open", session: "s5", append: true });
    expect(events).toContainEqual({ type: "started", id: "s5" });
  });
});

describe("relay link", () => {
  let handlers: RelayHandlers;
  let relayLink: { send: any; fetch: any; close: any; ready: boolean };
  const machine = { label: "abcd", name: "mbp", pub: "key" };

  beforeEach(() => {
    relayLink = {
      send: jest.fn(),
      fetch: jest.fn(async () => new Response(JSON.stringify({ id: "p1", host: "mbp" }), { status: 200 })),
      close: jest.fn(),
      ready: true,
    };
    (globalThis as any).RELAY = {
      open: jest.fn((_m: unknown, h: RelayHandlers) => {
        handlers = h;
        return relayLink;
      }),
      noticeOutcome: () => "unrelated",
    };
  });

  it("opens through the relay and asks /me inside it", async () => {
    link = createLink({ mode: "relay", machine });
    await flush();
    expect((globalThis as any).RELAY.open).toHaveBeenCalledWith(machine, expect.anything(), undefined);
    handlers.onopen({});
    await flush();
    expect(relayLink.fetch).toHaveBeenCalledWith("/me", {});
    expect(link.getState()).toMatchObject({ connected: true, host: "mbp" });
    link.send({ type: "usage" });
    expect(relayLink.send).toHaveBeenCalledWith({ type: "usage" });
  });

  it("opens the socket the native app's way when given one", async () => {
    const dial = jest.fn();
    link = createLink({ mode: "relay", machine, dial });
    await flush();
    expect((globalThis as any).RELAY.open).toHaveBeenCalledWith(machine, expect.anything(), dial);
  });

  it("tells the computer when the app goes off and on screen, and tries again at once when it comes back", async () => {
    let changed: (visible: boolean) => void = () => {};
    let back: () => void = () => {};
    const unwatch = jest.fn();
    let shown = false;
    const visibility = {
      visible: () => shown,
      watch: (c: (v: boolean) => void, b: () => void) => {
        changed = c;
        back = b;
        return unwatch;
      },
    };
    link = createLink({ mode: "relay", machine, visibility });
    await flush();
    handlers.onopen({});
    await flush();
    // Linked while off screen: the computer hears so first.
    expect(relayLink.send).toHaveBeenCalledWith({ type: "visible", visible: false });
    shown = true;
    changed(true);
    expect(relayLink.send).toHaveBeenLastCalledWith({ type: "visible", visible: true });
    // Dropped and waiting to try again: back online goes now, without a word about being seen.
    handlers.onclose!({ kind: "gone", detail: "" });
    const sends = relayLink.send.mock.calls.length;
    back();
    expect((globalThis as any).RELAY.open).toHaveBeenCalledTimes(2);
    expect(relayLink.send.mock.calls.length).toBe(sends);
    link.close();
    expect(unwatch).toHaveBeenCalled();
  });

  it("an offline computer is marked, and a closed link tries again", async () => {
    link = createLink({ mode: "relay", machine });
    await flush();
    handlers.onstatus!({ pc: false, since: 5_000 });
    expect(link.getState()).toMatchObject({ connected: false, pcOffline: 5 });
    handlers.onclose!({ kind: "gone", detail: "" });
    await jest.advanceTimersByTimeAsync(500);
    expect((globalThis as any).RELAY.open).toHaveBeenCalledTimes(2);
  });

  it("a link the relay refuses is not tried again", async () => {
    link = createLink({ mode: "relay", machine });
    const events: LinkEvent[] = [];
    link.subscribeEvents((e) => events.push(e));
    await flush();
    handlers.onclose!({ kind: "signed_out", detail: "" });
    await jest.advanceTimersByTimeAsync(10_000);
    expect(events).toContainEqual({ type: "closed", kind: "signed_out", detail: "" });
    expect((globalThis as any).RELAY.open).toHaveBeenCalledTimes(1);
  });

  it("a busy relay is a toast and a retry", async () => {
    link = createLink({ mode: "relay", machine });
    const events: LinkEvent[] = [];
    link.subscribeEvents((e) => events.push(e));
    await flush();
    handlers.onclose!({ kind: "limit", detail: "sockets" });
    expect(events).toContainEqual({ type: "toast", text: "The relay is busy (sockets). Trying again in a moment." });
    await jest.advanceTimersByTimeAsync(500);
    expect((globalThis as any).RELAY.open).toHaveBeenCalledTimes(2);
  });
});

describe("waking a cloud environment", () => {
  let handlers: RelayHandlers;
  let relayLink: { send: any; fetch: any; close: any; ready: boolean };
  const machine = { label: "abcd", name: "cloud", pub: "key" };
  const start = { type: "start", env: "/w", agent: "claude", text: "hi", settings: [] };

  beforeEach(() => {
    relayLink = {
      send: jest.fn(),
      fetch: jest.fn(async () => new Response(JSON.stringify({ id: "p1", host: "cloud" }), { status: 200 })),
      close: jest.fn(),
      ready: true,
    };
    (globalThis as any).RELAY = {
      open: jest.fn((_m: unknown, h: RelayHandlers) => {
        handlers = h;
        return relayLink;
      }),
      noticeOutcome: () => "unrelated",
    };
  });

  // A link whose computer is away, with `answer` as the account host's word on a wake.
  async function away(answer: () => Promise<WakeAnswer>) {
    const wake = jest.fn(answer);
    link = createLink({ mode: "relay", machine, wake });
    const events: LinkEvent[] = [];
    link.subscribeEvents((e) => events.push(e));
    await flush();
    handlers.onstatus!({ pc: false, since: 5_000 });
    return { l: link, wake, events };
  }

  it("asks once, says it is waking, and sends what waited once the server is back", async () => {
    const { l, wake } = await away(async () => ({ woke: true }));
    expect(l.wake(start)).toBe(true);
    expect(l.wake()).toBe(true);
    await flush();
    expect(wake).toHaveBeenCalledTimes(1);
    expect(l.getState()).toMatchObject({ waking: true, wakeRefused: "" });
    expect(relayLink.send).not.toHaveBeenCalledWith(start);
    handlers.onstatus!({ pc: true });
    handlers.onopen({});
    await flush();
    expect(relayLink.send).toHaveBeenCalledWith(start);
    expect(l.getState()).toMatchObject({ connected: true, waking: false });
  });

  it("asks nothing while the computer is there, or while the relay itself is out of reach", async () => {
    const wake = jest.fn(async () => ({ woke: true }) as WakeAnswer);
    link = createLink({ mode: "relay", machine, wake });
    await flush();
    expect(link.wake(start)).toBe(false);
    handlers.onopen({});
    await flush();
    expect(link.wake(start)).toBe(false);
    expect(wake).not.toHaveBeenCalled();
  });

  it("asks nothing on a link that cannot wake its computer", async () => {
    link = createLink({ mode: "relay", machine });
    await flush();
    handlers.onstatus!({ pc: false, since: 5_000 });
    expect(link.wake(start)).toBe(false);
  });

  it("a refused wake says the service's sentence and drops what waited", async () => {
    const said = "This month's 20 cloud hours are used up.";
    const { l, events } = await away(async () => ({ refused: said }));
    l.wake(start);
    await flush();
    expect(l.getState()).toMatchObject({ waking: false, wakeRefused: said });
    expect(events).toContainEqual({ type: "wake-refused", message: said });
    handlers.onstatus!({ pc: true });
    handlers.onopen({});
    await flush();
    expect(relayLink.send).not.toHaveBeenCalledWith(start);
    expect(l.getState().wakeRefused).toBe("");
  });

  it("a wake that fails to reach the account host is a refusal to try again", async () => {
    const { l, wake, events } = await away(async () => {
      throw new Error("offline");
    });
    l.wake();
    await flush();
    expect(events).toContainEqual({ type: "wake-refused", message: "Could not wake it. Try again." });
    l.wake();
    await flush();
    expect(wake).toHaveBeenCalledTimes(2);
  });

  it("a computer that is no cloud environment is not asked again, and a start waiting is dropped as before", async () => {
    const { l, wake, events } = await away(async () => ({ none: true }));
    l.wake(start);
    await flush();
    expect(l.getState().waking).toBe(false);
    expect(events).toContainEqual({ type: "error", message: "Not connected. Try again once it reconnects." });
    expect(l.wake(start)).toBe(false);
    expect(wake).toHaveBeenCalledTimes(1);
  });

  it("a wake whose server never comes back is given up on, so the next press asks again and replaces the start", async () => {
    const { l, wake, events } = await away(async () => ({ woke: true }));
    l.wake(start);
    await flush();
    await jest.advanceTimersByTimeAsync(WAKE_MS);
    expect(l.getState().waking).toBe(false);
    expect(events).toContainEqual({ type: "wake-late" });
    const again = { ...start, text: "hi again" };
    l.wake(again);
    await flush();
    expect(wake).toHaveBeenCalledTimes(2);
    handlers.onstatus!({ pc: true });
    handlers.onopen({});
    await flush();
    const starts = relayLink.send.mock.calls.map((c: unknown[]) => c[0]).filter((m: { type: string }) => m.type === "start");
    expect(starts).toEqual([again]);
  });

  it("holds one start: a second press while it wakes replaces the first", async () => {
    const { l } = await away(async () => ({ woke: true }));
    l.wake(start);
    l.wake({ ...start, text: "from the full form" });
    await flush();
    handlers.onstatus!({ pc: true });
    handlers.onopen({});
    await flush();
    const starts = relayLink.send.mock.calls.map((c: unknown[]) => c[0]).filter((m: { type: string }) => m.type === "start");
    expect(starts).toEqual([{ ...start, text: "from the full form" }]);
  });

  it("a wake the account turns down as signed out ends the link as the relay's would", async () => {
    const { l, events } = await away(async () => ({ signedOut: true }));
    l.wake(start);
    await flush();
    expect(l.getState().waking).toBe(false);
    expect(events).toContainEqual({ type: "closed", kind: "signed_out", detail: "" });
  });
});

describe("useLink", () => {
  it("follows the part of the state it selects", async () => {
    const { link: l, ws } = await linkedLocal();
    const wrapper = ({ children }: { children: ReactNode }) => createElement(LinkContext.Provider, { value: l }, children);
    const { result } = await renderHook(() => useLink((s) => s.inbox), { wrapper });
    expect(result.current).toEqual([]);
    await act(() => ws.say({ type: "inbox", host: "mbp", sessions: [{ id: "s1" }] }));
    expect(result.current).toEqual([{ id: "s1" }]);
  });
});

describe("retryNow", () => {
  it("drops the socket and starts over at once", async () => {
    const { link: l, ws } = await linkedLocal();
    l.retryNow();
    expect(ws.closed).toBe(true);
    expect(l.getState().connected).toBe(false);
    await flush();
    expect(FakeSealed.all.length).toBe(2);
  });
});
