// Every computer's sessions in one list: what needs you from any of them
// first, then each computer's own; a link only to the online ones; opening a
// session picks its computer and opens it on the link already up.
import { act, fireEvent, renderRouter, screen } from "expo-router/testing-library";
import { Text } from "react-native";

import { pickedComputer, pick } from "../account/picked";
import { closeAll, LINGER_MS } from "../account/pool";
import type { Place } from "../account/usePlaces";
import type { InboxSession, LinkState } from "../lib/model";
import { allRows, AllSessions } from "./AllSessions";
import type { HeldLink } from "./demo";
import { testAccount } from "./test-account";

const now = Math.floor(Date.now() / 1000);
const row = (id: string, status: string, over: Partial<InboxSession> = {}) =>
  ({ id, title: `t-${id}`, agent: "claude", status, project: "web", updated: now - 120, ...over }) as InboxSession;

const studio = { label: "aaaaaaaaaaaaaaaa", name: "Studio", pub: "A", kind: "app", online: true };
const box = { label: "bbbbbbbbbbbbbbbb", name: "Build box", pub: "B", kind: "server", online: true };
const air = { label: "cccccccccccccccc", name: "Air", pub: "C", kind: "app", online: false, last_seen_at: now - 86_400 };

const inboxes: Record<string, InboxSession[]> = {
  [studio.label]: [row("s1", "working"), row("s2", "needs_input", { updated: now - 30, asks: { kind: "permission", text: "rm x" } })],
  [box.label]: [row("b1", "error", { updated: now - 10 }), row("b2", "idle", { project: "api", title: "deploy" })],
};

const mockLinks: Record<string, HeldLink & { closed?: boolean }> = {};
jest.mock("../account/relay", () => ({
  relayLink: (computer: { label: string; name: string }) => {
    const { heldLink } = jest.requireActual("./demo") as typeof import("./demo");
    const link = heldLink({ host: computer.name, inbox: mockInboxes()[computer.label] ?? [] }) as HeldLink & { closed?: boolean };
    link.close = () => {
      link.closed = true;
    };
    mockLinks[computer.label] = link;
    return link;
  },
}));
const mockInboxes = () => inboxes;

async function settle() {
  for (let i = 0; i < 12; i++) await act(async () => {});
}

async function show() {
  const account = testAccount({ "/machines": [200, JSON.stringify([studio, box, air])] });
  const { Slot } = jest.requireActual("expo-router");
  const view = await renderRouter(
    {
      _layout: () => (
        <account.Provider>
          <Slot />
        </account.Provider>
      ),
      all: AllSessions,
      "s/[session]": () => <Text>a session</Text>,
    },
    { initialUrl: "/all" },
  );
  await settle();
  return view;
}

beforeEach(() => {
  closeAll();
  pick(null);
  for (const k of Object.keys(mockLinks)) delete mockLinks[k];
});

describe("the list of all computers", () => {
  it("puts what needs you first from any computer, then the rest by state, each row naming its computer", async () => {
    await show();
    const needs = screen.getByRole("header", { name: "Needs you · 2" });
    expect(needs).toBeTruthy();
    // Newest first: the build box's failure, then the studio's question.
    const labels = screen.getAllByRole("button").map((b) => String(b.props.accessibilityLabel));
    expect(labels.filter((l) => /^(t-|deploy)/.test(l)).map((l) => l.split(", ")[0])).toEqual(["t-b1", "t-s2", "t-s1", "deploy"]);
    expect(screen.getByRole("button", { name: /^t-b1, Failed, Build box · / })).toBeTruthy();
    expect(screen.getByRole("button", { name: /^t-s2, Studio · Needs you/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: /^deploy, Build box · / })).toBeTruthy();
    // A computer with sessions has no heading of its own.
    expect(screen.queryByRole("header", { name: "Studio" })).toBeNull();
  });

  it("reaches only the online computers, and says when the others were last seen", async () => {
    await show();
    expect(Object.keys(mockLinks).sort()).toEqual([studio.label, box.label]);
    expect(screen.getByRole("header", { name: "Air" })).toBeTruthy();
    expect(screen.getByText("Last seen 1d ago")).toBeTruthy();
  });

  it("opens a session on its computer's link, which becomes the computer picked", async () => {
    await show();
    await fireEvent.press(screen.getByRole("button", { name: /^deploy,/ }));
    await settle();
    expect(screen.getByText("a session")).toBeTruthy();
    expect(pickedComputer()?.label).toBe(box.label);
    expect(mockLinks[box.label].sent).toContainEqual({ type: "open", session: "b2" });
    expect(mockLinks[studio.label].sent).not.toContainEqual(expect.objectContaining({ type: "open" }));
  });

  it("searches every computer at once", async () => {
    await show();
    await fireEvent.changeText(screen.getByLabelText("Search sessions"), "deploy");
    const labels = screen.getAllByRole("button").map((b) => String(b.props.accessibilityLabel));
    expect(labels.filter((l) => /^(t-|deploy)/.test(l)).map((l) => l.split(", ")[0])).toEqual(["deploy"]);
    // A computer not reached is left out.
    expect(screen.queryByRole("header", { name: "Air" })).toBeNull();
    await fireEvent.changeText(screen.getByLabelText("Search sessions"), "billing");
    expect(screen.getByRole("header", { name: "No sessions match “billing”" })).toBeTruthy();
  });

  it("narrows to one computer and to a state", async () => {
    await show();
    await fireEvent.press(screen.getByRole("button", { name: "Computers, All computers" }));
    await fireEvent.press(screen.getByRole("button", { name: /^Build box, 2 · 1 needs you/ }));
    const titles = () => screen.getAllByRole("button").map((b) => String(b.props.accessibilityLabel)).filter((l) => /^(t-|deploy)/.test(l)).map((l) => l.split(", ")[0]);
    expect(titles()).toEqual(["t-b1", "deploy"]);
    await fireEvent.press(screen.getByRole("radio", { name: "Working · 0" }));
    expect(screen.getByRole("header", { name: "No working sessions in Build box" })).toBeTruthy();
    await fireEvent.press(screen.getByRole("button", { name: "Clear filters" }));
    expect(titles()).toHaveLength(4);
  });

  it("lets go of the links a moment after it closes", async () => {
    const view = await show();
    jest.useFakeTimers();
    try {
      await view.unmount();
      expect(mockLinks[studio.label].closed).toBeUndefined();
      await act(async () => jest.advanceTimersByTime(LINGER_MS));
      expect(mockLinks[studio.label].closed).toBe(true);
      expect(mockLinks[box.label].closed).toBe(true);
    } finally {
      jest.useRealTimers();
    }
  });
});

describe("the groups", () => {
  const state = (over: Partial<LinkState>) => ({ connected: true, host: "", inbox: [], pcOffline: null, me: null, ...over }) as unknown as LinkState;

  it("says what a computer with no sessions shows instead, the ones not online last", () => {
    const places: Place[] = [
      { computer: air, state: null },
      { computer: studio, state: state({ inbox: [] }) },
      { computer: box, state: state({ connected: false, inbox: [] }) },
    ];
    expect(allRows(places).notes.map((c) => [c.computer.name, c.line])).toEqual([
      ["Studio", "No sessions yet"],
      ["Build box", "Reaching Build box through the relay"],
      ["Air", "Last seen 1d ago"],
    ]);
  });

  it("folds each computer's workers under their captain, and lets a search find them", () => {
    // The two computers have a session of one id: a swarm is its own computer's.
    const places: Place[] = [
      { computer: studio, state: state({ inbox: [row("cap", "idle"), row("w1", "working", { opener: "cap" }), row("w2", "idle", { opener: "cap" })] }) },
      { computer: box, state: state({ inbox: [row("cap", "idle"), row("x", "idle", { opener: "gone" })] }) },
    ];
    const rows = allRows(places).rows.map((r) => [r.computer.name, r.s.id, r.swarm?.workers.length ?? 0, r.swarm?.status]);
    expect(rows).toEqual([
      ["Studio", "cap", 2, "working"],
      ["Build box", "cap", 0, undefined],
      ["Build box", "x", 0, undefined],
    ]);
    expect(allRows(places, "t-w").rows.map((r) => [r.s.id, r.swarm])).toEqual([
      ["w1", undefined],
      ["w2", undefined],
    ]);
  });
});
