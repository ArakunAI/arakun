import { act, fireEvent, renderRouter, screen, within } from "expo-router/testing-library";
import { Text } from "react-native";

import { pick, pickedComputer } from "../account/picked";
import { LinkContext } from "../lib/link";
import type { LinkState } from "../lib/model";
import { loadListPrefs, resetListPrefs } from "../lib/listPrefs";
import { doneHeading, narrow, needsYou, noneLine, stateGroups } from "../lib/sessions";
import { currentToast } from "../lib/toast";
import { lastToast, LOADING_DELAY_MS } from "../ui";
import { heldLink, type HeldLink } from "./demo";
import { changeWords, placeLine, REFRESH_WAIT_MS, SessionList } from "./SessionList";
import { testAccount } from "./test-account";

// The list has the account button; these tests have no account.
const { Provider: NoAccount } = testAccount({}, null);

// The scenarios of phone/src/routes/list.test.tsx.

const now = Math.floor(Date.now() / 1000);
// The heading over a session that ended two minutes ago: "Done today", but for two minutes after midnight.
const DONE = doneHeading(now - 120, now);
const row = (id: string, status: string, over = {}) => ({ id, title: `t-${id}`, agent: "claude", status, project: "web", updated: now - 120, ...over });
const inbox = [
  row("a", "working"),
  row("b", "idle", { project: "api" }),
  row("c", "needs_input", { asks: { kind: "permission", text: "rm x" } }),
  row("d", "error", { agent: "codex" }),
  row("e", "idle"),
] as LinkState["inbox"];

/** The list at `/`, a session at `/s/<id>` naming itself. */
async function show(link: HeldLink) {
  return renderRouter(
    {
      index: () => (
        <NoAccount>
          <LinkContext.Provider value={link}>
            <SessionList />
          </LinkContext.Provider>
        </NoAccount>
      ),
      "s/[session]": () => <Text>a session</Text>,
    },
    { initialUrl: "/" },
  );
}

/** Each group's heading, then the titles of its rows. The list is flat: a heading, then its rows. */
const groups = () => {
  const out: string[][] = [];
  for (const el of screen.queryAllByTestId(/^(group|row)-/)) {
    if (String(el.props.testID).startsWith("group-")) out.push([within(el).getByRole("header").props.children]);
    else out.at(-1)?.push(String(el.props.accessibilityLabel).split(", ")[0]);
  }
  return out;
};

const rowOf = (id: string) => screen.getByRole("button", { name: new RegExp(`^(t-)?${id},`) });

beforeEach(resetListPrefs);

describe("the filters", () => {
  const chip = (name: RegExp) => screen.getByRole("radio", { name });

  it("say how many sessions each would list, and narrow the list to one state", async () => {
    await show(heldLink({ inbox, host: "mbp" }));
    expect(chip(/^All · 5$/).props.accessibilityState).toEqual({ checked: true });
    await fireEvent.press(chip(/^Working · 1$/));
    expect(groups()).toEqual([["Working · 1", "t-a"]]);
    expect(chip(/^Working/).props.accessibilityState).toEqual({ checked: true });
    await fireEvent.press(chip(/^Done · 2$/));
    expect(groups()).toEqual([[DONE, "t-b", "t-e"]]);
  });

  it("narrow to a project picked from the sheet, and keep what needs you countable", async () => {
    await show(heldLink({ inbox, host: "mbp" }));
    await fireEvent.press(screen.getByRole("button", { name: "Projects, All projects" }));
    expect(screen.getByRole("button", { name: /^web, 4 · 2 need you/ })).toBeTruthy();
    await fireEvent.press(screen.getByRole("button", { name: /^api, 1/ }));
    expect(groups()).toEqual([[DONE, "t-b"]]);
    expect(screen.getByRole("button", { name: "Projects, api" })).toBeTruthy();
    // Of every project: a filter never hides that a session waits.
    await fireEvent.press(chip(/^Needs you · 2$/));
    expect(groups()).toEqual([["Needs you · 2", "t-c", "t-d"]]);
  });

  it("say what the filters left out, and clear them", async () => {
    await show(heldLink({ inbox: [row("b", "idle", { project: "api" }), row("e", "idle")] as LinkState["inbox"], host: "mbp" }));
    await fireEvent.press(screen.getByRole("button", { name: "Projects, All projects" }));
    await fireEvent.press(screen.getByRole("button", { name: /^api, 1/ }));
    await fireEvent.press(chip(/^Working · 0$/));
    expect(screen.getByRole("header", { name: "No working sessions in api" })).toBeTruthy();
    await fireEvent.press(screen.getByRole("button", { name: "Clear filters" }));
    expect(groups()).toEqual([[DONE, "t-b", "t-e"]]);
  });

  it("are kept for the computer, and open as they were left", async () => {
    const kept: string[] = [];
    await loadListPrefs({ load: async () => JSON.stringify({ mbp: { show: "done" }, other: { show: "working" } }), save: async (v) => (kept.push(v ?? ""), true) });
    await show(heldLink({ inbox, host: "mbp" }));
    expect(groups()).toEqual([[DONE, "t-b", "t-e"]]);
    await fireEvent.press(chip(/^All · 5$/));
    expect(JSON.parse(kept.at(-1) ?? "{}")).toEqual({ mbp: { show: "all" }, other: { show: "working" } });
  });

  it("step aside for a search, which looks through everything and says how many it found", async () => {
    await show(heldLink({ inbox, host: "mbp" }));
    await fireEvent.press(chip(/^Working · 1$/));
    await fireEvent.changeText(screen.getByLabelText("Search sessions"), "web");
    expect(screen.queryByRole("radio")).toBeNull();
    expect(screen.getByText("4 sessions match “web”")).toBeTruthy();
    await fireEvent.changeText(screen.getByLabelText("Search sessions"), "api");
    expect(screen.getByText("1 session matches “api”")).toBeTruthy();
  });

  it("offer no project to pick when there is one", async () => {
    await show(heldLink({ inbox: [row("a", "idle")] as LinkState["inbox"], host: "mbp" }));
    expect(screen.queryByRole("button", { name: /^Projects/ })).toBeNull();
    expect(chip(/^All · 1$/)).toBeTruthy();
  });
});

describe("holding a row", () => {
  const hold = (id: string) => fireEvent(rowOf(id), "longPress");

  it("pins the session to the top of this phone, and lets it go again", async () => {
    await show(heldLink({ inbox, host: "mbp" }));
    await hold("e");
    await fireEvent.press(screen.getByRole("button", { name: "Pin to the top, On this phone" }));
    // The list draws its first rows only: what is done is below these.
    expect(groups().slice(0, 3)).toEqual([
      ["Needs you · 2", "t-c", "t-d"],
      ["Pinned", "t-e"],
      ["Working · 1", "t-a"],
    ]);
    await hold("e");
    await fireEvent.press(screen.getByRole("button", { name: "Unpin" }));
    expect(groups().map((g) => g[0])).not.toContain("Pinned");
  });

  it("is an action of the row for a screen reader, which cannot hold", async () => {
    await show(heldLink({ inbox, host: "mbp" }));
    expect(rowOf("e").props.accessibilityActions).toEqual([{ name: "longpress", label: "More" }]);
    await fireEvent(rowOf("e"), "accessibilityAction", { nativeEvent: { actionName: "longpress" } });
    expect(screen.getByRole("button", { name: /^Pin to the top/ })).toBeTruthy();
  });

  it("offers no Archive on a computer that archives in its own window only", async () => {
    await show(heldLink({ inbox: [row("e", "idle", { place: "/w/web", settled: false })] as LinkState["inbox"], host: "mbp" }));
    await hold("e");
    expect(screen.queryByRole("button", { name: /^Archive/ })).toBeNull();
  });

  it("archives on a server, says so with Undo, and restores from there", async () => {
    const link = heldLink({ inbox: [row("e", "idle", { place: "/w/web", settled: false }), row("a", "working", { place: "/w/web" })] as LinkState["inbox"], host: "mbp", archives: true });
    await show(link);
    await hold("e");
    await fireEvent.press(screen.getByRole("button", { name: /^Archive, Leaves the list/ }));
    expect(link.sent.at(-1)).toEqual({ type: "archive_sessions", place: "/w/web", ids: ["e"] });
    expect(lastToast()).toBe("Archived");
    await act(async () => currentToast().action?.onPress());
    expect(link.sent.at(-1)).toEqual({ type: "restore_sessions", place: "/w/web", ids: ["e"] });
  });
});

describe("holding a working row", () => {
  it("says it must stop before it can be archived", async () => {
    await show(heldLink({ inbox: [row("a", "working", { place: "/w/web" })] as LinkState["inbox"], host: "mbp", archives: true }));
    await fireEvent(rowOf("a"), "longPress");
    expect(screen.getByRole("button", { name: "Archive, Stop it first: it is working" }).props.accessibilityState).toMatchObject({ disabled: true });
  });
});

describe("the list", () => {
  it("puts what needs you first, then what works, then what is done", async () => {
    await show(heldLink({ inbox, host: "mbp" }));
    expect(groups()).toEqual([
      ["Needs you · 2", "t-c", "t-d"],
      ["Working · 1", "t-a"],
      [DONE, "t-b", "t-e"],
    ]);
  });

  it("folds what ended more than a week ago, and unfolds it under its month", async () => {
    const old = [row("a", "idle"), row("b", "idle", { updated: now - 40 * 86400 }), row("c", "idle", { updated: now - 41 * 86400 })] as LinkState["inbox"];
    await show(heldLink({ inbox: old, host: "mbp" }));
    expect(groups()).toEqual([[DONE, "t-a"]]);
    await fireEvent.press(screen.getByRole("button", { name: "Show 2 older" }));
    expect(groups().flat()).toEqual(expect.arrayContaining(["t-b", "t-c"]));
    await fireEvent.press(screen.getByRole("button", { name: "Show fewer" }));
    expect(groups()).toEqual([[DONE, "t-a"]]);
  });

  it("lists the older ones at once when nothing ended this week", async () => {
    await show(heldLink({ inbox: [row("b", "idle", { updated: now - 40 * 86400 })] as LinkState["inbox"], host: "mbp" }));
    expect(rowOf("b")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /older|fewer/ })).toBeNull();
  });

  it("names the computer as its title", async () => {
    await show(heldLink({ inbox, host: "mbp" }));
    expect(screen.getByRole("header", { name: "mbp" })).toBeTruthy();
  });

  it("says each state in words next to its mark", async () => {
    await show(heldLink({ inbox, host: "mbp" }));
    expect(rowOf("c").props.accessibilityLabel).toContain("Needs you · Run: rm x");
    expect(within(rowOf("c")).getByTestId("mark-needsYou", { includeHiddenElements: true })).toBeTruthy();
    expect(rowOf("a").props.accessibilityLabel).toContain("Working · Claude Code");
    expect(within(rowOf("a")).getByTestId("mark-working", { includeHiddenElements: true })).toBeTruthy();
    expect(within(rowOf("d")).getByText("Failed")).toBeTruthy();
    expect(within(rowOf("d")).getByText("Codex · 2m ago · web")).toBeTruthy();
    expect(within(rowOf("d")).getByTestId("mark-failed", { includeHiddenElements: true })).toBeTruthy();
    // A finished one is a single line: its project and its age, under the heading that says Done.
    expect(rowOf("e").props.accessibilityLabel).toBe("t-e, Done · 2m ago · web");
    expect(within(rowOf("e")).getByText("web")).toBeTruthy();
    expect(within(rowOf("e")).getByText("2m")).toBeTruthy();
    expect(within(rowOf("e")).queryByTestId(/^mark-/, { includeHiddenElements: true })).toBeNull();
  });

  it("searches titles and projects, and says what found nothing", async () => {
    await show(heldLink({ inbox, host: "mbp" }));
    const box = screen.getByLabelText("Search sessions");
    await fireEvent.changeText(box, "API");
    expect(groups()).toEqual([[DONE, "t-b"]]);
    await fireEvent.changeText(box, "billing");
    expect(groups()).toEqual([]);
    expect(screen.getByRole("header", { name: "No sessions match “billing”" })).toBeTruthy();
    // Not the empty list: no button but the account and the +, only what found nothing.
    expect(screen.getAllByRole("button").map((b) => b.props.accessibilityLabel)).toEqual(["Account", "New session"]);
  });

  it("leaves archived sessions out until asked, and lets a search find them", async () => {
    const old = [row("c", "needs_input"), row("f", "idle", { settled: true }), row("g", "error", { settled: true, pr: "https://github.com/a/b/pull/7" })] as LinkState["inbox"];
    await show(heldLink({ inbox: old, host: "mbp" }));
    expect(screen.queryByTestId("row-f")).toBeNull();
    // An archived session that failed is not waiting on anyone.
    expect(screen.getByRole("header", { name: "Needs you · 1" })).toBeTruthy();
    await fireEvent.press(screen.getByRole("button", { name: "Show 2 archived" }));
    expect(groups().at(-1)).toEqual(["Archived", "t-f", "t-g"]);
    expect(rowOf("f").props.accessibilityLabel).toContain("Archived · 2m ago");
    await fireEvent.press(screen.getByRole("button", { name: "Hide archived" }));
    expect(screen.queryByTestId("row-f")).toBeNull();
    // A search looks through them too, by the pull request as well.
    await fireEvent.changeText(screen.getByLabelText("Search sessions"), "pull/7");
    expect(screen.getByTestId("row-g")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /archived/ })).toBeNull();
  });

  it("says so when every session is archived", async () => {
    await show(heldLink({ inbox: [row("f", "idle", { settled: true })] as LinkState["inbox"], host: "mbp" }));
    expect(screen.getByRole("header", { name: "No open sessions" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Show 1 archived" })).toBeTruthy();
  });

  it("says there are no sessions yet, and how to start one", async () => {
    await show(heldLink({ inbox: [], host: "mbp" }));
    expect(screen.getByText("No sessions yet")).toBeTruthy();
    expect(screen.getByText("Start one with +, or on the computer.")).toBeTruthy();
  });

  it("shows nothing for the first 400 ms, then what it reads", async () => {
    jest.useFakeTimers();
    try {
      await show(heldLink());
      await act(async () => jest.advanceTimersByTime(LOADING_DELAY_MS - 50));
      expect(screen.queryByText("Reading sessions")).toBeNull();
      await act(async () => jest.advanceTimersByTime(50));
      expect(screen.getByText("Reading sessions")).toBeTruthy();
    } finally {
      jest.useRealTimers();
    }
  });

  it("says it is reaching the computer picked through the relay while the link comes up", async () => {
    jest.useFakeTimers();
    pick({ label: "aaaaaaaaaaaaaaaa", name: "Studio", pub: "AAAA" });
    try {
      await show(heldLink({ connected: false }));
      await act(async () => jest.advanceTimersByTime(LOADING_DELAY_MS));
      expect(screen.getByText("Reaching Studio through the relay")).toBeTruthy();
      expect(screen.getByText("Arakun must be running on the computer, signed in to the same GitHub account.")).toBeTruthy();
    } finally {
      pick(null);
      jest.useRealTimers();
    }
  });

  it("says what failed, and Try again, when the computer is away before its list came", async () => {
    const link = heldLink({ connected: false, pcOffline: now - 600 });
    link.retryNow = jest.fn();
    await show(link);
    expect(screen.getByRole("header", { name: "Couldn't reach the computer" })).toBeTruthy();
    expect(screen.getByText(/^Arakun on it has been away since /)).toBeTruthy();
    await fireEvent.press(screen.getByRole("button", { name: "Try again" }));
    expect(link.retryNow).toHaveBeenCalled();
  });

  it("keeps the list readable under the offline banner", async () => {
    const link = heldLink({ inbox, host: "mbp" });
    await show(link);
    await act(async () => link.set({ connected: false }));
    expect(screen.getByText(/^Offline since /)).toBeTruthy();
    expect(groups()).toHaveLength(3);
    await act(async () => link.set({ connected: true }));
    expect(screen.queryByText(/Offline/)).toBeNull();
  });

  it("opens a session through the link, over the list", async () => {
    const link = heldLink({ inbox, host: "mbp" });
    const router = await show(link);
    await fireEvent.press(rowOf("a"));
    expect(link.sent).toEqual([{ type: "open", session: "a" }]);
    expect(router.getPathname()).toBe("/s/a");
    expect(screen.getByText("a session")).toBeTruthy();
  });

  it("marks a muted session", async () => {
    await show(heldLink({ inbox, host: "mbp", me: { muted: ["b"] } as LinkState["me"] }));
    expect(rowOf("b").props.accessibilityLabel).toBe("t-b, Muted, Done · 2m ago · api");
  });
});

describe("a row", () => {
  it("ends its line with the project, and the branch when that is not the project's own folder", async () => {
    const rows = [
      row("a", "working", { env: "env/quiet-heron" }),
      row("b", "working", { env: "web" }),
      row("c", "needs_input", { env: "env/brave-otter", asks: { kind: "question", text: "Which plan?" } }),
    ] as LinkState["inbox"];
    await show(heldLink({ inbox: rows, host: "mbp" }));
    expect(within(rowOf("a")).getByText("Working · Claude Code · web · env/quiet-heron")).toBeTruthy();
    expect(within(rowOf("b")).getByText("Working · Claude Code · web")).toBeTruthy();
    expect(within(rowOf("c")).getByText("Needs you · Which plan? · web · env/brave-otter")).toBeTruthy();
  });

  it("says how much the session changed, in the row and to a screen reader", async () => {
    await show(heldLink({ inbox: [row("a", "working", { added: 24, removed: 6 }), row("b", "idle")] as LinkState["inbox"], host: "mbp" }));
    expect(within(rowOf("a")).getByText("+24")).toBeTruthy();
    expect(within(rowOf("a")).getByText("−6")).toBeTruthy();
    expect(rowOf("a").props.accessibilityLabel).toBe("t-a, Working · Claude Code · web, 24 lines added, 6 removed");
    expect(within(rowOf("b")).queryByText(/^[+−]/)).toBeNull();
  });

  it("names where a session runs", () => {
    expect(placeLine({ project: "web", env: "env/a" })).toBe("env/a");
    expect(placeLine({ project: "web", env: "env/a" }, true)).toBe("web · env/a");
    expect(placeLine({ project: "web", env: "web" }, true)).toBe("web");
    expect(placeLine({ project: "web" })).toBe("");
    expect(placeLine({ env: "scratch" }, true)).toBe("scratch");
  });

  it("words a change", () => {
    expect(changeWords({ added: 1, removed: 0 })).toBe("1 line added");
    expect(changeWords({ added: 0, removed: 3 })).toBe("3 lines removed");
    expect(changeWords({ added: 2, removed: 1 })).toBe("2 lines added, 1 removed");
    expect(changeWords({})).toBe("");
  });
});

describe("a permission in the list", () => {
  const asking = [
    row("p", "needs_input", { title: "Fix the relay", env: "env/brave-otter", asks: { kind: "permission", text: "cargo test", call: "c1" } }),
    row("q", "needs_input", { asks: { kind: "question", text: "Which plan?", call: "c2" } }),
  ] as LinkState["inbox"];
  // The session as the computer sends it once opened: the request and its options.
  const options = [
    { id: "yes", name: "Allow", kind: "allow_once" },
    { id: "no", name: "Deny", kind: "reject_once" },
  ];
  const arrive = (link: HeldLink) =>
    act(async () => link.set({ session: { ...link.getState().session!, loaded: true, permission: { tool_call_id: "c1", title: "cargo test", options } } }));
  const settle = async () => {
    for (let i = 0; i < 10; i++) await act(async () => {});
  };

  it("shows what is asked, with Deny and Hold to allow", async () => {
    await show(heldLink({ inbox: asking, host: "mbp" }));
    const card = screen.getByRole("button", { name: "Fix the relay, Claude Code asks permission · web · env/brave-otter, cargo test" });
    expect(within(card).getByText("cargo test")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Deny, Fix the relay" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Hold to allow, or press twice, Fix the relay" })).toBeTruthy();
    // A question is answered in the session: its row has one line and no buttons.
    expect(rowOf("q").props.accessibilityLabel).toContain("Needs you · Which plan?");
    expect(screen.getAllByRole("button", { name: /^Deny/ })).toHaveLength(1);
  });

  it("opens the session for an automation, which one line can't show enough of to allow", async () => {
    const text = "Claude Code wants to add an automation: Fix failing checks";
    await show(heldLink({ inbox: [row("g", "needs_input", { asks: { kind: "automation", text, call: "c3" } })] as LinkState["inbox"], host: "mbp" }));
    expect(rowOf("g").props.accessibilityLabel).toContain(`Needs you · ${text}`);
    expect(screen.queryByRole("button", { name: /allow|deny/i })).toBeNull();
  });

  it("denies with the request's reject-once option, without leaving the list", async () => {
    const link = heldLink({ inbox: asking, host: "mbp" });
    const router = await show(link);
    await fireEvent.press(screen.getByRole("button", { name: "Deny, Fix the relay" }));
    expect(link.sent).toEqual([{ type: "open", session: "p" }]);
    expect(screen.getByText("Sending")).toBeTruthy();
    await arrive(link);
    await settle();
    expect(link.sent).toEqual([{ type: "open", session: "p" }, { type: "close" }, { type: "permission", session: "p", option: "no", call: "c1" }]);
    expect(router.getPathname()).toBe("/");
    // The computer's list drops the request: the card goes.
    await act(async () => link.set({ inbox: [row("p", "working"), asking[1]] as LinkState["inbox"] }));
    expect(screen.queryByRole("button", { name: "Deny, Fix the relay" })).toBeNull();
  });

  it("allows on the second press of a screen reader or a keyboard", async () => {
    const link = heldLink({ inbox: asking, host: "mbp" });
    await show(link);
    const hold = screen.getByRole("button", { name: /^Hold to allow/ });
    await fireEvent(hold, "accessibilityAction", { nativeEvent: { actionName: "activate" } });
    expect(link.sent).toEqual([]);
    await fireEvent(screen.getByRole("button", { name: /^Press again to allow/ }), "accessibilityAction", { nativeEvent: { actionName: "activate" } });
    await arrive(link);
    await settle();
    expect(link.sent.at(-1)).toEqual({ type: "permission", session: "p", option: "yes", call: "c1" });
  });

  it("opens the session from the top of the card", async () => {
    const link = heldLink({ inbox: asking, host: "mbp" });
    const router = await show(link);
    await fireEvent.press(rowOf("Fix the relay"));
    expect(router.getPathname()).toBe("/s/p");
  });

  it("turns both buttons off while the computer is away", async () => {
    await show(heldLink({ inbox: asking, host: "mbp", connected: false }));
    expect(screen.getByRole("button", { name: "Deny, Fix the relay" })).toBeDisabled();
    expect(screen.getByRole("button", { name: /^Hold to allow/ })).toBeDisabled();
  });

  it("says so when the request was answered elsewhere first, and gives the buttons back", async () => {
    const link = heldLink({ inbox: asking, host: "mbp" });
    await show(link);
    await fireEvent.press(screen.getByRole("button", { name: "Deny, Fix the relay" }));
    // The session opens and asks nothing any more.
    await act(async () => link.set({ session: { ...link.getState().session!, loaded: true, permission: null } }));
    await settle();
    expect(lastToast()).toBe("Already answered");
    expect(screen.getByRole("button", { name: "Deny, Fix the relay" })).toBeTruthy();
    expect(link.sent.some((m) => (m as { type: string }).type === "permission")).toBe(false);
  });
});

describe("a swarm in the list", () => {
  // A captain that rests while its workers go on: one works, one asks, one failed, and one a worker started is done.
  const swarm = [
    row("cap", "idle", { captain: true }),
    row("w1", "working", { opener: "cap" }),
    row("w2", "needs_input", { opener: "cap", asks: { kind: "permission", text: "npm test", call: "c1" } }),
    row("w3", "error", { opener: "cap" }),
    row("w4", "idle", { opener: "w1" }),
    row("e", "idle"),
  ] as LinkState["inbox"];

  it("folds the workers under their captain's row, which counts them and works while they do", async () => {
    await show(heldLink({ inbox: swarm, host: "mbp" }));
    expect(groups()).toEqual([
      ["Needs you · 1", "t-w2"],
      ["Working · 1", "t-cap"],
      [DONE, "t-e"],
    ]);
    expect(rowOf("cap").props.accessibilityLabel).toBe("t-cap, Working · Claude Code · web, 4 workers · 1 needs you · 1 working · 1 failed");
    expect(within(rowOf("cap")).getByText("4 workers · 1 needs you · 1 working · 1 failed")).toBeTruthy();
    // The filters count rows, so a folded worker is in none.
    expect(screen.getByRole("radio", { name: /^All · 3$/ })).toBeTruthy();
    expect(screen.getByRole("radio", { name: /^Working · 1$/ })).toBeTruthy();
  });

  it("keeps a worker that asks on a row of its own, with its answers", async () => {
    await show(heldLink({ inbox: swarm, host: "mbp" }));
    expect(screen.getByRole("button", { name: "Deny, t-w2" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Hold to allow, or press twice, t-w2" })).toBeTruthy();
  });

  it("gives a worker a row of its own in a search", async () => {
    await show(heldLink({ inbox: swarm, host: "mbp" }));
    await fireEvent.changeText(screen.getByLabelText("Search sessions"), "t-w");
    expect(groups()).toEqual([
      ["Needs you · 2", "t-w2", "t-w3"],
      ["Working · 1", "t-w1"],
      [DONE, "t-w4"],
    ]);
  });

  it("counts a finished swarm on its captain's line", async () => {
    await show(heldLink({ inbox: [row("cap", "idle"), row("w1", "idle", { opener: "cap" }), row("w2", "idle", { opener: "cap" })] as LinkState["inbox"], host: "mbp" }));
    expect(groups()).toEqual([[DONE, "t-cap"]]);
    expect(rowOf("cap").props.accessibilityLabel).toContain(", 2 workers");
    expect(within(rowOf("cap")).getByText("2 workers")).toBeTruthy();
  });

  it("says a session leads before it has a worker", async () => {
    await show(heldLink({ inbox: [row("cap", "working", { captain: true }), row("a", "working")] as LinkState["inbox"], host: "mbp" }));
    expect(rowOf("cap").props.accessibilityLabel).toBe("t-cap, Working · Claude Code · web, Captain");
    expect(rowOf("a").props.accessibilityLabel).toBe("t-a, Working · Claude Code · web");
  });

  it("archives a resting captain while its workers go on", async () => {
    await show(heldLink({ inbox: swarm.map((s) => ({ ...s, place: "/w/web" })), host: "mbp", archives: true }));
    await fireEvent(rowOf("cap"), "longPress");
    // The row shows the swarm at work; the captain itself has stopped.
    expect(screen.getByRole("button", { name: /^Archive, Leaves the list/ }).props.accessibilityState).toMatchObject({ disabled: false });
  });
});

describe("a long list", () => {
  it("draws only the rows near the screen", async () => {
    const many = Array.from({ length: 500 }, (_, i) => row(`n${i}`, "idle")) as LinkState["inbox"];
    await show(heldLink({ inbox: many, host: "mbp" }));
    const drawn = screen.queryAllByTestId(/^row-/).length;
    expect(drawn).toBeGreaterThan(0);
    expect(drawn).toBeLessThan(100);
  });
});

describe("pulling the list down", () => {
  // The test renderer keeps the control as a prop of the list, not as an element of its own.
  const pull = () => screen.getByTestId("sessions").props.refreshControl;

  it("starts the link over, and spins until the computer's list comes", async () => {
    const link = heldLink({ inbox, host: "mbp" });
    link.retryNow = jest.fn();
    await show(link);
    expect(pull().props.refreshing).toBe(false);
    await act(async () => pull().props.onRefresh());
    expect(link.retryNow).toHaveBeenCalled();
    expect(pull().props.refreshing).toBe(true);
    await act(async () => link.set({ inbox: [...inbox] }));
    expect(pull().props.refreshing).toBe(false);
  });

  it("stops spinning when no list comes", async () => {
    jest.useFakeTimers();
    try {
      const link = heldLink({ inbox, host: "mbp" });
      await show(link);
      await act(async () => pull().props.onRefresh());
      expect(pull().props.refreshing).toBe(true);
      await act(async () => jest.advanceTimersByTime(REFRESH_WAIT_MS));
      expect(pull().props.refreshing).toBe(false);
    } finally {
      jest.useRealTimers();
    }
  });
});

describe("the computer's name", () => {
  const machines = (n: number) =>
    JSON.stringify(
      [
        { label: "aaaaaaaaaaaaaaaa", name: "mbp", pub: "AAAA", kind: "app", online: true },
        { label: "bbbbbbbbbbbbbbbb", name: "Build box", pub: "BBBB", kind: "server", online: true },
      ].slice(0, n),
    );
  const me = JSON.stringify({ github_id: 1, login: "octo", flags: [], plan: "free", notices: [] });

  async function signedIn(computers: number) {
    const account = testAccount({ "/me": [200, me], "/machines": [200, machines(computers)] });
    await renderRouter(
      {
        index: () => (
          <account.Provider>
            <LinkContext.Provider value={heldLink({ inbox, host: "mbp" })}>
              <SessionList />
            </LinkContext.Provider>
          </account.Provider>
        ),
        all: () => <Text>every computer</Text>,
      },
      { initialUrl: "/" },
    );
    for (let i = 0; i < 10; i++) await act(async () => {});
  }

  afterEach(() => pick(null));

  it("opens the computers when the account has several, and switches to the one tapped", async () => {
    pick({ label: "aaaaaaaaaaaaaaaa", name: "mbp", pub: "AAAA" });
    await signedIn(2);
    await fireEvent.press(screen.getByRole("button", { name: "mbp, switch computers" }));
    for (let i = 0; i < 10; i++) await act(async () => {});
    expect(screen.getByRole("button", { name: /^All computers/ })).toBeTruthy();
    await fireEvent.press(screen.getByRole("button", { name: /^Build box/ }));
    expect(pickedComputer()?.label).toBe("bbbbbbbbbbbbbbbb");
  });

  it("is plain text with one computer", async () => {
    await signedIn(1);
    expect(screen.getByRole("header", { name: "mbp" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /switch computers/ })).toBeNull();
  });
});

describe("the groups", () => {
  // Noon on 16 December 2026, in the zone the tests run in.
  const noon = new Date(2026, 11, 16, 12).getTime() / 1000;
  const at = (days: number, status = "idle") => ({ id: `d${days}`, status, updated: noon - days * 86400 }) as LinkState["inbox"][number];

  it("puts a finished session under the day it ended, then its month", () => {
    expect(doneHeading(noon - 3600, noon)).toBe("Done today");
    expect(doneHeading(noon - 13 * 3600, noon)).toBe("Done yesterday");
    expect(doneHeading(noon - 6 * 86400, noon)).toBe("Done this week");
    expect(doneHeading(noon - 7 * 86400, noon)).toBe("Done in December");
    expect(doneHeading(noon - 30 * 86400, noon)).toBe("Done in November");
    expect(doneHeading(noon - 400 * 86400, noon)).toBe("Done in November 2025");
  });

  it("counts what is older than a week, and lists it when asked", () => {
    const rows = [at(0), at(1), at(3), at(4), at(9), at(40)];
    const week = stateGroups(rows, (s) => s, { now: noon });
    expect(week.groups.map((g) => [g.name, g.data.length])).toEqual([["Done today", 1], ["Done yesterday", 1], ["Done this week", 2]]);
    expect(week.older).toBe(2);
    const all = stateGroups(rows, (s) => s, { now: noon, all: true });
    expect(all.groups.map((g) => g.name).slice(-2)).toEqual(["Done in December", "Done in November"]);
    expect(all.older).toBe(0);
  });

  it("narrows to a scope and a state, and forgets a scope that is gone", () => {
    const of = (s: LinkState["inbox"][number]) => ({ name: s.project, s });
    const web = narrow(inbox, of, "web", "all");
    expect(web.rows.map((s) => s.id)).toEqual(["a", "c", "d", "e"]);
    expect(web.counts).toEqual({ all: 4, needs: 2, working: 1, done: 1 });
    expect(web.scopes).toEqual([
      { name: "web", count: 4, needs: 2, working: 1 },
      { name: "api", count: 1, needs: 0, working: 0 },
    ]);
    expect(narrow(inbox, of, "api", "needs").rows.map((s) => s.id)).toEqual(["c", "d"]);
    expect(narrow(inbox, of, "gone", "done")).toMatchObject({ scope: "", counts: { all: 5 } });
    expect(noneLine("needs")).toBe("No sessions need you");
    expect(noneLine("done", "api")).toBe("No finished sessions in api");
  });

  it("puts a pinned session under Pinned, however old, unless it needs you", () => {
    const rows = [at(0, "working"), at(1, "error"), at(40)];
    const { groups, older } = stateGroups(rows, (s) => s, { now: noon, pins: ["d0", "d1", "d40"] });
    expect(groups.map((g) => [g.name, g.data.map((s) => s.id)])).toEqual([["Needs you", ["d1"]], ["Pinned", ["d0", "d40"]]]);
    expect(older).toBe(0);
  });

  it("keeps a waiting or working session out of the days, however old", () => {
    const { groups, older } = stateGroups([at(50, "error"), at(60, "working")], (s) => s, { now: noon });
    expect(groups.map((g) => [g.name, g.count])).toEqual([["Needs you", 1], ["Working", 1]]);
    expect(older).toBe(0);
  });
});

describe("needsYou", () => {
  it("is true for a question, a permission and an error", () => {
    expect(needsYou({ status: "needs_input" })).toBe(true);
    expect(needsYou({ status: "error" })).toBe(true);
    expect(needsYou({ status: "idle" })).toBe(false);
    expect(needsYou({ status: "working" })).toBe(false);
  });
});
