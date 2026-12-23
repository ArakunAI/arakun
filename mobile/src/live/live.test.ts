import type { Link } from "../lib/link";
import { emptyLink, type InboxSession, type LinkEvent, type LinkState } from "../lib/model";
import cases from "../../test/live/updates.json";
import { firstUpdate, LOOK_MS, REFUSED_MS, startLive } from "./live";

const NOW = 1766480000_000;
const works: InboxSession = { id: "s1", title: "Fix the login redirect", status: "working", updated: 1766479000 };
const idle: InboxSession = { ...works, status: "idle" };

function fakeLink(patch: Partial<LinkState> = {}) {
  let s: LinkState = { ...emptyLink(), connected: true, me: { live: false }, inbox: [works], ...patch };
  const subs = new Set<() => void>();
  const heard = new Set<(e: LinkEvent) => void>();
  const posts: unknown[] = [];
  const link = {
    getState: () => s,
    subscribe: (fn: () => void) => (subs.add(fn), () => subs.delete(fn)),
    subscribeEvents: (fn: (e: LinkEvent) => void) => (heard.add(fn), () => heard.delete(fn)),
    fetch: async (path: string, init: RequestInit) => {
      posts.push([path, JSON.parse(String(init.body)).live]);
      return { ok: true } as Response;
    },
  } as unknown as Link;
  return {
    link,
    posts,
    set(next: Partial<LinkState>) {
      s = { ...s, ...next };
      for (const fn of subs) fn();
    },
    relinked: () => heard.forEach((fn) => fn({ type: "linked" })),
  };
}

const keys = { p256dh: "BCVx", auth: "BTBZ" };
const sub = (token: string) => ["/push", { endpoint: `https://host/${token}`, keys }];

function setup({ first = fakeLink(), running = null as { computer: string; token?: string } | null, wanted = true as boolean | null } = {}) {
  let active: Link | null = first.link;
  let computer: { label: string; name: string } | null = { label: "a", name: "studio" };
  const phone = { onScreen: true, allowed: true, refuses: false, current: running };
  const started: [string, Record<string, unknown>][] = [];
  const heard = new Set<() => void>();
  const native = {
    allowed: () => phone.allowed,
    keys: () => keys,
    current: () => phone.current,
    start: jest.fn(async (name: string, update: string) => {
      if (phone.refuses) throw new Error("no");
      started.push([name, JSON.parse(update)]);
      phone.current = { computer: name };
    }),
    end: jest.fn(async () => void (phone.current = null)),
    forget: jest.fn(async () => void (phone.current = null)),
  };
  const live = startLive({
    native,
    activeLink: () => active,
    subscribeActiveLink: (fn) => (heard.add(fn), () => heard.delete(fn)),
    computer: () => computer,
    onScreen: () => phone.onScreen,
    endpoint: (token) => `https://host/${token}`,
  });
  if (wanted !== null) live.setWanted(wanted);
  return {
    first,
    live,
    native,
    phone,
    started,
    pass: (ms = LOOK_MS) => jest.advanceTimersByTimeAsync(ms),
    token(token: string) {
      phone.current = { computer: computer?.name ?? "", token };
      live.look();
    },
    use(link: Link | null, next = computer) {
      active = link;
      computer = next;
      for (const fn of heard) fn();
    },
  };
}

beforeEach(() => jest.useFakeTimers({ now: NOW }));
afterEach(() => jest.useRealTimers());

describe("what an activity shows first", () => {
  const says = (patch: Partial<LinkState>) => JSON.parse(firstUpdate({ ...emptyLink(), ...patch }, NOW) ?? "null");

  it("has the fields the computer's updates have", () => {
    expect(Object.keys(says({ inbox: [works] })).sort()).toEqual(Object.keys(cases[0].update).sort());
    expect(says({ inbox: [works] })).toMatchObject({ v: cases[0].update.v, at: NOW / 1000, id: "s1", status: "working", since: null, working: 1, waiting: 0 });
  });

  it("names the session that waits, and leaves out a failed and a muted one", () => {
    const asks: InboxSession = { id: "s2", title: "B", status: "needs_input", updated: 5, asks: { kind: "permission", text: "npm test" } };
    const inbox: InboxSession[] = [works, asks, { id: "s3", status: "error", updated: 1 }, { id: "s4", status: "working", updated: 1 }];
    expect(says({ inbox, me: { muted: ["s4"] } })).toMatchObject({ id: "s2", asks: "Run: npm test", working: 1, waiting: 1 });
  });

  it("knows since when the open session works", () => {
    const session = { id: "s1", elapsed_ms: 4000, elapsedAt: NOW - 1000 } as LinkState["session"];
    expect(says({ inbox: [works], session }).since).toBe(NOW / 1000 - 5);
  });

  it("is nothing when no session works", () => {
    expect(firstUpdate({ ...emptyLink(), inbox: [idle] }, NOW)).toBeNull();
  });
});

describe("starting one", () => {
  it("waits for a session that works, the app on screen and the person's switch", async () => {
    const t = setup({ first: fakeLink({ inbox: [idle] }), wanted: null });
    t.phone.onScreen = false;
    t.first.set({ inbox: [works] });
    await t.pass();
    t.live.setWanted(true);
    await t.pass();
    expect(t.started).toEqual([]);
    t.phone.onScreen = true;
    t.live.look();
    await t.pass();
    expect(t.started).toEqual([["studio", expect.objectContaining({ id: "s1" })]]);
  });

  it("starts none for a computer that can't update it, and ends the one there is", async () => {
    const t = setup({ first: fakeLink({ me: {} }), running: { computer: "studio", token: "aa" } });
    await t.pass(5000);
    expect(t.native.end).toHaveBeenCalled();
    expect(t.started).toEqual([]);
  });

  it("asks iOS again a minute after it refused, not before", async () => {
    const t = setup();
    t.phone.refuses = true;
    t.live.setWanted(true);
    await t.pass();
    const asked = t.native.start.mock.calls.length;
    t.phone.refuses = false;
    t.first.set({ usage: null });
    await t.pass(5000);
    expect(t.native.start).toHaveBeenCalledTimes(asked);
    await t.pass(REFUSED_MS);
    t.first.set({ usage: null });
    await t.pass();
    expect(t.started).toHaveLength(1);
  });

  it("does not bring back one the person took away, until other work starts", async () => {
    const t = setup();
    await t.pass();
    t.phone.current = null;
    t.live.swiped();
    await t.pass(5000);
    expect(t.started).toHaveLength(1);
    t.first.set({ inbox: [works, { id: "s2", status: "working" }] });
    await t.pass();
    expect(t.started).toHaveLength(2);
  });
});

describe("telling the computer", () => {
  it("hands it each token once, and again when the link comes back", async () => {
    const t = setup();
    await t.pass();
    expect(t.first.posts).toEqual([]);
    t.token("aa");
    await t.pass();
    t.first.set({ usage: null });
    await t.pass();
    expect(t.first.posts).toEqual([sub("aa")]);
    t.token("bb");
    await t.pass();
    t.first.relinked();
    await t.pass();
    expect(t.first.posts).toEqual([sub("aa"), sub("bb"), sub("bb")]);
  });

  it("keeps the one an earlier run of the app started", async () => {
    const t = setup({ running: { computer: "studio", token: "aa" } });
    await t.pass();
    expect(t.started).toEqual([]);
    expect(t.first.posts).toEqual([sub("aa")]);
  });

  it("lets go of one that is gone", async () => {
    const t = setup({ first: fakeLink({ inbox: [idle], me: { live: true } }) });
    await t.pass(5000);
    expect(t.first.posts).toEqual([["/push", null]]);
  });
});

describe("ending one", () => {
  it("ends it and tells the computer when switched off", async () => {
    const t = setup();
    await t.pass();
    t.token("aa");
    await t.pass();
    t.live.setWanted(false);
    await t.pass();
    expect(t.phone.current).toBeNull();
    expect(t.first.posts).toEqual([sub("aa"), ["/push", null]]);
  });

  it("starts a new one for another computer, also one of the same name", async () => {
    const t = setup();
    await t.pass();
    t.token("aa");
    await t.pass();
    const other = fakeLink();
    t.use(other.link, { label: "b", name: "studio" });
    await t.pass(5000);
    expect(t.native.end).toHaveBeenCalledTimes(1);
    expect(t.started).toHaveLength(2);
    expect(other.posts).toEqual([]);
  });

  it("forgets it on signing out, also while one starts", async () => {
    const t = setup();
    let go = () => {};
    t.native.start.mockImplementationOnce(() => new Promise<void>((done) => (go = done)));
    await t.pass();
    t.use(null, null);
    t.live.signedOut();
    go();
    await t.pass();
    expect(t.native.forget).toHaveBeenCalledTimes(2);
  });
});
