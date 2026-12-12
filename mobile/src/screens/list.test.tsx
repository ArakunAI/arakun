import { act, fireEvent, renderRouter, screen, within } from "expo-router/testing-library";
import { Text } from "react-native";

import { pick } from "../account/picked";
import { LinkContext } from "../lib/link";
import type { LinkState } from "../lib/model";
import { needsYou } from "../lib/sessions";
import { LOADING_DELAY_MS } from "../ui";
import { heldLink, type HeldLink } from "./demo";
import { SessionList } from "./SessionList";
import { testAccount } from "./test-account";

// The list has the account button; these tests have no account.
const { Provider: NoAccount } = testAccount({}, null);

// The scenarios of phone/src/routes/list.test.tsx.

const now = Math.floor(Date.now() / 1000);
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

/** Each group's heading, then the titles of its rows. */
const groups = () =>
  screen.queryAllByTestId(/^group-/).map((g) => [
    within(g).getByRole("header").props.children,
    ...within(g)
      .getAllByRole("button")
      .map((b) => String(b.props.accessibilityLabel).split(", ")[0]),
  ]);

const rowOf = (id: string) => screen.getByRole("button", { name: new RegExp(`^t-${id},`) });

describe("the list", () => {
  it("puts what needs you first, then the rest by project", async () => {
    await show(heldLink({ inbox, host: "mbp" }));
    expect(groups()).toEqual([
      ["Needs you · 2", "t-c", "t-d"],
      ["web", "t-a", "t-e"],
      ["api", "t-b"],
    ]);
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
    expect(within(rowOf("d")).getByText("Codex · 2m ago")).toBeTruthy();
    expect(within(rowOf("d")).getByTestId("mark-failed", { includeHiddenElements: true })).toBeTruthy();
    expect(within(rowOf("e")).getByText("Done · 2m ago")).toBeTruthy();
    expect(within(rowOf("e")).queryByTestId(/^mark-/, { includeHiddenElements: true })).toBeNull();
  });

  it("searches titles and projects, and says what found nothing", async () => {
    await show(heldLink({ inbox, host: "mbp" }));
    const box = screen.getByLabelText("Search sessions");
    await fireEvent.changeText(box, "API");
    expect(groups()).toEqual([["api", "t-b"]]);
    await fireEvent.changeText(box, "billing");
    expect(groups()).toEqual([]);
    expect(screen.getByRole("header", { name: "No sessions match “billing”" })).toBeTruthy();
    // Not the empty list: no button but the account and the +, only what found nothing.
    expect(screen.getAllByRole("button").map((b) => b.props.accessibilityLabel)).toEqual(["Account", "New session"]);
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
    expect(rowOf("b").props.accessibilityLabel).toBe("t-b, Muted, Done · 2m ago");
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
