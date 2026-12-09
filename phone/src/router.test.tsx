import { QueryClient } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createAppRouter, followLink, onLinkEvent } from "./router";
import { setActiveLink } from "../../mobile/src/lib/api";
import { keepWaiting, loadWaiting } from "../../mobile/src/lib/drafts";
import { fakeLink } from "./test/screen";
import { useSaid } from "../../mobile/src/lib/account";
import { noteNoticeOpen, openSession, pairMessage, resetStart, whereTo } from "../../mobile/src/lib/start";
import { render, renderHook, screen } from "@testing-library/react";
import { Crashed } from "./routes/crashed";
import type { Link } from "../../mobile/src/lib/link";
import { PIN_KEY, TOKEN_KEY } from "../../mobile/src/lib/token";

// The computer's sealed socket, faked: it never answers unless a test says so.
const sealed = vi.hoisted(() => ({ links: [] as { opts: any; h: any }[] }));
vi.mock("../../mobile/src/lib/sealed", () => ({
  openSealed: (opts: any, h: any) => {
    sealed.links.push({ opts, h });
    return { send() {}, close() {}, fetch: () => new Promise(() => {}), ready: false };
  },
}));

// The page's scripts, faked: which way in this is, and what the account says.
function fakeRelay(over: Record<string, unknown> = {}) {
  (globalThis as any).RELAY = {
    forgetOldPairing() {},
    detect: async () => null,
    boot: async () => ({ screen: "signin" }),
    machines: async () => ({ list: [] }),
    open: vi.fn(() => ({ send() {}, close() {}, fetch: () => new Promise(() => {}), ready: false })),
    unreachable: () => "Could not reach h.",
    tapSentence: () => "Pick the computer that notification came from to open its session.",
    forgetAccountState() {},
    ...over,
  };
}

/** Where the page lands, starting at `hash`. */
async function land(hash: string): Promise<string> {
  history.replaceState(null, "", `/${hash}`);
  const router = createAppRouter(new QueryClient({ defaultOptions: { queries: { retry: false } } }));
  await router.load();
  return router.state.location.pathname;
}

const machine = (label: string) => ({ label, pub: "AAAA", name: `pc-${label}` });

beforeEach(() => {
  sealed.links = [];
  localStorage.clear();
  // A computer that never answers: the link waits, nothing fails.
  vi.stubGlobal("fetch", () => new Promise(() => {}));
});

afterEach(() => {
  resetStart();
  vi.unstubAllGlobals();
  delete (globalThis as any).RELAY;
});

describe("where the page lands", () => {
  it("takes the old session link #s=abc to /s/abc", async () => {
    fakeRelay();
    localStorage.setItem(TOKEN_KEY, "tok");
    expect(await land("#s=abc")).toBe("/s/abc");
  });

  it("asks for a pairing code on the computer's own server without a token", async () => {
    fakeRelay();
    expect(await land("#/inbox")).toBe("/pair");
  });

  it("pairs with the code in the QR link once, also when the router asks again meanwhile", async () => {
    fakeRelay();
    history.replaceState(null, "", "/?p=123456&k=abcdefghij234567");
    const qc = new QueryClient();
    const first = whereTo("/", qc);
    // Dropping the code from the address makes the router load again before the pairing is done.
    while (!sealed.links.length) await new Promise((r) => setTimeout(r, 0));
    const second = whereTo("/", qc);
    const [{ opts, h }] = sealed.links;
    // The code goes inside the socket, checked against the key the link names.
    expect(opts.label).toBe("abcdefghij234567");
    expect(opts.greeting.pair.code).toBe("123456");
    expect(location.search).toBe("");
    h.onopen({ type: "paired", token: "tok", id: "p1", name: "iPhone", host: "mbp" }, "abcdefghij234567");
    expect(await first).toBe("/inbox");
    expect(await second).toBe("/inbox");
    expect(localStorage.getItem(TOKEN_KEY)).toBe("tok");
    expect(localStorage.getItem(PIN_KEY)).toBe("abcdefghij234567");
    expect(sealed.links.filter((l) => l.opts.greeting.pair).length).toBe(1);
  });

  it("opens the inbox on the computer's own server with a token", async () => {
    fakeRelay();
    localStorage.setItem(TOKEN_KEY, "tok");
    expect(await land("")).toBe("/inbox");
  });

  it("takes the old Sessions tab to the one list", async () => {
    fakeRelay();
    localStorage.setItem(TOKEN_KEY, "tok");
    expect(await land("#/sessions")).toBe("/inbox");
  });

  it("asks to sign in on the account host when signed out", async () => {
    fakeRelay({ detect: async () => "account" });
    expect(await land("#/inbox")).toBe("/signin");
  });

  it("says the address moved on an old relay host", async () => {
    fakeRelay({ detect: async () => "update" });
    expect(await land("")).toBe("/moved");
  });

  it("says it cannot connect when the account host failed", async () => {
    fakeRelay({ detect: async () => "unreachable" });
    expect(await land("#/inbox")).toBe("/fatal");
  });

  it("connects to the only computer of the account", async () => {
    const pc = machine("aaaaaaaaaaaaaaaa");
    const open = vi.fn(() => ({ send() {}, close() {}, fetch: () => new Promise(() => {}), ready: false }));
    fakeRelay({ detect: async () => "account", boot: async () => ({ screen: "connect", me: { login: "rik" }, machines: [pc], machine: pc }), open });
    expect(await land("")).toBe("/inbox");
    expect(open).toHaveBeenCalledWith(pc, expect.anything(), undefined);
  });

  it("lists the computers when there are several", async () => {
    const list = [machine("aaaaaaaaaaaaaaaa"), machine("bbbbbbbbbbbbbbbb")];
    fakeRelay({ detect: async () => "account", boot: async () => ({ screen: "list", me: { login: "rik" }, machines: list, machine: null }) });
    expect(await land("#/inbox")).toBe("/computers");
  });

  it("takes a session link to the computer opened last", async () => {
    const list = [machine("aaaaaaaaaaaaaaaa"), machine("bbbbbbbbbbbbbbbb")];
    localStorage.setItem("arakun.machine", "bbbbbbbbbbbbbbbb");
    const open = vi.fn(() => ({ send() {}, close() {}, fetch: () => new Promise(() => {}), ready: false }));
    fakeRelay({ detect: async () => "account", boot: async () => ({ screen: "list", me: { login: "rik" }, machines: list, machine: null }), open });
    expect(await land("#s=abc")).toBe("/s/abc");
    expect(open).toHaveBeenCalledWith(list[1], expect.anything(), undefined);
  });

  it("lists the computers for a session link with no computer to take it to", async () => {
    const list = [machine("aaaaaaaaaaaaaaaa"), machine("bbbbbbbbbbbbbbbb")];
    fakeRelay({ detect: async () => "account", boot: async () => ({ screen: "list", me: { login: "rik" }, machines: list, machine: null }) });
    expect(await land("#/s/abc")).toBe("/computers");
  });
});

describe("what the link says", () => {
  it("goes back to the list with the relay's sentence on a refusal", () => {
    fakeRelay();
    const go = vi.fn();
    onLinkEvent({ type: "closed", kind: "refused", detail: "That computer removed this phone." }, new QueryClient(), go);
    expect(go).toHaveBeenCalledWith("/computers");
    expect(renderHook(() => useSaid()).result.current).toBe("That computer removed this phone.");
  });

  it("shows sign-in when the relay says the session is gone", () => {
    fakeRelay();
    const qc = new QueryClient();
    const go = vi.fn();
    onLinkEvent({ type: "closed", kind: "signed_out", detail: "" }, qc, go);
    expect(go).toHaveBeenCalledWith("/signin");
    expect(qc.getQueryData(["me"])).toEqual({ screen: "signin" });
  });

  it("asks for a code again when the computer let go of this phone", () => {
    fakeRelay();
    const go = vi.fn();
    onLinkEvent({ type: "unpaired", message: "This phone is no longer paired." }, new QueryClient(), go);
    expect(go).toHaveBeenCalledWith("/pair");
    expect(pairMessage()).toBe("This phone is no longer paired.");
  });

  it("opens a session the New session form started, in place of the form", () => {
    const go = vi.fn();
    onLinkEvent({ type: "started", id: "a b" }, new QueryClient(), go);
    expect(go).toHaveBeenCalledWith("/s/a%20b", { replace: true });
  });
});

describe("a session opened from a notification", () => {
  const fakeLink = () => {
    const calls: string[] = [];
    const link = { send: (m: { type: string }) => calls.push(m.type), watchNotice: () => calls.push("watch") } as unknown as Link;
    return { link, calls };
  };

  it("is watched after it is opened, with several computers", () => {
    const { link, calls } = fakeLink();
    noteNoticeOpen("abc", 2);
    openSession(link, "abc");
    expect(calls).toEqual(["open", "watch"]);
  });

  it("is not watched with one computer", () => {
    const { link, calls } = fakeLink();
    noteNoticeOpen("abc", 1);
    openSession(link, "abc");
    expect(calls).toEqual(["open"]);
  });
});

describe("a screen that throws", () => {
  it("shows what happened and a Reload button, not a white page", async () => {
    const router = createAppRouter(new QueryClient());
    const Shown = router.options.defaultErrorComponent;
    expect(Shown).toBe(Crashed);
    const boom = new Error("boom");
    boom.stack = "Error: boom\n    at Screen (screen.tsx:1:1)";
    render(<Crashed error={boom} reset={() => {}} />);
    expect(screen.getByRole("alert").textContent).toContain("This screen stopped working");
    expect(screen.getByRole("button", { name: "Reload" })).toBeTruthy();
    // What it threw is folded under Details, with the stack, to copy.
    const details = screen.getByText("Details").closest("details")!;
    expect(details.open).toBe(false);
    expect(details.querySelector("pre")?.textContent).toContain("at Screen (screen.tsx:1:1)");
    expect(screen.getByRole("button", { name: "Copy" })).toBeTruthy();
  });
});

describe("messages written while the computer was away", () => {
  beforeEach(() => {
    localStorage.clear();
    (globalThis as any).RELAY = { scoped: (key: string) => key };
  });
  afterEach(() => setActiveLink(null));
  const sends = (link: ReturnType<typeof fakeLink>) => link.sent.filter((m) => (m as { type: string }).type === "send");

  it("go out for every session once the computer is back, from any screen, once", () => {
    keepWaiting("a", { text: "one", sent: "s1" });
    keepWaiting("b", { text: "two", sent: "s2" });
    const link = fakeLink({ connected: false });
    setActiveLink(link);
    const stop = followLink(new QueryClient(), vi.fn());
    expect(sends(link)).toEqual([]);
    link.set({ connected: true });
    link.emit({ type: "linked" });
    expect(sends(link)).toEqual([
      { type: "send", session: "a", text: "one", sent: "s1" },
      { type: "send", session: "b", text: "two", sent: "s2" },
    ]);
    expect(loadWaiting("a")).toEqual([]);
    link.emit({ type: "linked" });
    expect(sends(link)).toHaveLength(2);
    stop();
  });

  it("go out at once when the computer is already back", () => {
    keepWaiting("a", { text: "one", sent: "s1" });
    const link = fakeLink();
    setActiveLink(link);
    const stop = followLink(new QueryClient(), vi.fn());
    expect(sends(link)).toEqual([{ type: "send", session: "a", text: "one", sent: "s1" }]);
    stop();
  });
});
