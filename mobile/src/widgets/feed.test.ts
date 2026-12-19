import type { Link } from "../lib/link";
import { emptyLink, type InboxSession, type LinkState } from "../lib/model";
import type { WatchSnapshot } from "../watch/format";
import { startFeed, WRITE_MS } from "./feed";

function fakeLink(state: Partial<LinkState> = {}) {
  let s: LinkState = { ...emptyLink(), ...state };
  const subs = new Set<() => void>();
  const link = { getState: () => s, subscribe: (fn: () => void) => (subs.add(fn), () => subs.delete(fn)) } as unknown as Link;
  return {
    link,
    subs,
    set(patch: Partial<LinkState>) {
      s = { ...s, ...patch };
      for (const fn of subs) fn();
    },
  };
}

const waiting: InboxSession = { id: "s1", title: "Fix the login redirect", status: "needs_input", updated: 1765899990, asks: { kind: "permission", text: "npm test", call: "t1" } };

function setup(first = fakeLink({ connected: true, host: "studio", inbox: [waiting] })) {
  let active: Link | null = first.link;
  let computer: string | null = "studio";
  const heard = new Set<() => void>();
  const written: WatchSnapshot[] = [];
  const feed = startFeed({
    activeLink: () => active,
    subscribeActiveLink: (fn) => (heard.add(fn), () => heard.delete(fn)),
    computer: () => computer,
    write: (list) => written.push(list),
  });
  return {
    first,
    feed,
    written,
    heard,
    use(link: Link | null, name: string | null = computer) {
      active = link;
      computer = name;
      for (const fn of heard) fn();
    },
  };
}

beforeEach(() => jest.useFakeTimers({ now: 1765900000_000 }));
afterEach(() => jest.useRealTimers());

describe("the widgets' feed", () => {
  it("writes the list of the link the screens use, without what only a watch reads", () => {
    const t = setup(fakeLink({ connected: true, host: "studio", inbox: [waiting], places: [{ path: "/w/web", project: "web" }] }));
    expect(t.written).toEqual([{ v: 1, at: 1765900000, computer: "studio", online: true, sessions: [{ id: "s1", title: "Fix the login redirect", status: "needs_input", updated: 1765899990, asks: "Run: npm test", call: "t1" }] }]);
  });

  it("writes a change at most once a second, and the last one always", () => {
    const t = setup();
    t.first.set({ inbox: [{ ...waiting, title: "A" }] });
    t.first.set({ inbox: [{ ...waiting, title: "B" }] });
    expect(t.written).toHaveLength(1);
    jest.advanceTimersByTime(WRITE_MS);
    expect(t.written.map((w) => w.sessions[0].title)).toEqual(["Fix the login redirect", "B"]);
  });

  it("writes nothing while the list stays as it was", () => {
    const t = setup();
    jest.advanceTimersByTime(5000);
    t.first.set({ usage: null, waking: true });
    jest.advanceTimersByTime(5000);
    expect(t.written).toHaveLength(1);
  });

  it("keeps what the widgets had until the computer sends its first list", () => {
    const starting = fakeLink({ connected: false, inbox: [] });
    const t = setup(starting);
    expect(t.written).toEqual([]);
    starting.set({ connected: true, inbox: [] });
    expect(t.written).toHaveLength(1);
    expect(t.written[0].sessions).toEqual([]);
  });

  it("says offline once a computer that had sent its list goes away", () => {
    const t = setup();
    jest.advanceTimersByTime(WRITE_MS);
    t.first.set({ connected: false });
    expect(t.written.at(-1)?.online).toBe(false);
  });

  it("follows the screens to another computer's link, and lets the old one go", () => {
    const t = setup();
    const other = fakeLink({ connected: true, host: "macbook", inbox: [] });
    jest.advanceTimersByTime(WRITE_MS);
    t.use(other.link, "macbook");
    expect(t.written.at(-1)).toMatchObject({ computer: "macbook", sessions: [] });
    expect(t.first.subs.size).toBe(0);
  });

  it("keeps the list when the screens let their link go", () => {
    const t = setup();
    t.use(null);
    jest.advanceTimersByTime(5000);
    expect(t.written).toHaveLength(1);
  });

  it("erases the widgets on sign-out, and writes again after the next sign-in", () => {
    const t = setup();
    t.feed.signedOut();
    expect(t.written.at(-1)).toEqual({ v: 1, at: 1765900000, computer: null, online: false, sessions: [] });
    jest.advanceTimersByTime(WRITE_MS);
    t.first.set({ inbox: [waiting] });
    expect(t.written.at(-1)?.computer).toBe("studio");
  });

  it("hears nothing more once stopped", () => {
    const t = setup();
    t.feed.stop();
    t.first.set({ inbox: [] });
    jest.advanceTimersByTime(5000);
    expect(t.written).toHaveLength(1);
    expect(t.heard.size).toBe(0);
  });
});
