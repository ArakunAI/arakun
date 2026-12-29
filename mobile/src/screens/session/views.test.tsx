/**
 * @jest-environment ./src/lib/page-environment.js
 */
import { router, Stack } from "expo-router";
import { act, fireEvent, renderRouter, screen, within } from "expo-router/testing-library";
import { Alert, Dimensions, Text } from "react-native";

import { setActiveLink } from "../../lib/api";
import { LinkContext } from "../../lib/link";
import { reduce, type Session, type Subagent } from "../../lib/model";
import { lastToast, LOADING_DELAY_MS } from "../../ui";
import { heldLink, type HeldLink } from "../demo";
import { SideContext } from "../pane";
import { SessionScreen } from "./SessionScreen";
import { latestStep, ranFor } from "./Subagents";

// What a session opens besides its words: the scenarios of
// phone/src/routes/session.pics.test.tsx, session.subagents.test.tsx and the
// changes and diff ones of session.test.tsx. The sheets' and subagents'
// history steps (`?sheet=`, `?subagent=`) are the page's.

const session = (over: Partial<Session> = {}): Session => ({
  loaded: true,
  id: "a",
  title: "Fix the build",
  agent: "claude",
  status: "idle",
  count: 0,
  from: 0,
  entries: [],
  permission: null,
  question: null,
  place: "p",
  ...over,
});

const g = globalThis as { RELAY?: unknown };
beforeEach(() => {
  localStorage.clear();
  g.RELAY = { scoped: (key: string) => key };
});
afterEach(() => {
  setActiveLink(null);
  jest.useRealTimers();
  delete g.RELAY;
});

/** `side`: next to the sidebar, as in a wide window. */
function show(link: HeldLink, side = false) {
  return renderRouter(
    {
      _layout: () => (
        <LinkContext.Provider value={link}>
          <SideContext.Provider value={side}>
            <Stack screenOptions={{ headerShown: false }} />
          </SideContext.Provider>
        </LinkContext.Provider>
      ),
      index: () => <Text>the list</Text>,
      "s/[session]": SessionScreen,
    },
    { initialUrl: "/s/a" },
  );
}

const tick = () => act(async () => jest.advanceTimersByTime(1));
const later = () => act(async () => jest.advanceTimersByTime(LOADING_DELAY_MS));
const typeOf = (m: unknown) => (m as { type: string }).type;
const press = (name: string | RegExp) => fireEvent.press(screen.getByRole("button", { name }));
const uris = () =>
  screen
    .queryAllByLabelText("shot")
    .map((el) => (el.props.source as { uri?: string } | undefined)?.uri)
    .filter(Boolean);

const picture = (bytes: number[]) =>
  ({ ok: true, headers: new Headers({ "Content-Type": "image/png" }), arrayBuffer: async () => new Uint8Array(bytes).buffer }) as Response;

describe("pictures", () => {
  it("fetches a picture of the computer's once, shows it in the row, and full screen on a tap", async () => {
    const link = heldLink({ session: session({ count: 1, entries: [{ type: "agent", text: "look ![shot](/image/x.png)" }] }) });
    let answer!: (r: Response) => void;
    const fetch = jest.fn(() => new Promise<Response>((r) => (answer = r)));
    link.fetch = fetch;
    setActiveLink(link);
    await show(link);
    await tick();
    expect(uris()).toEqual([]);
    // A tap while it is on its way waits for the same fetch.
    await fireEvent.press(screen.getByRole("imagebutton", { name: "shot" }));
    await act(async () => answer(picture([1, 2, 3])));
    await tick();
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(fetch).toHaveBeenCalledWith("/image/x.png", undefined);
    // In the row, and over everything.
    expect(uris()).toEqual(["data:image/png;base64,AQID", "data:image/png;base64,AQID"]);
    expect(screen.getByRole("header", { name: "shot" })).toBeTruthy();
    await press("Close");
    expect(uris()).toEqual(["data:image/png;base64,AQID"]);
  });

  it("tries again after a fetch that failed", async () => {
    const link = heldLink({ session: session({ count: 1, entries: [{ type: "agent", text: "look ![shot](/image/x.png)" }] }) });
    const fetch = jest.fn().mockRejectedValueOnce(new Error("not connected")).mockResolvedValueOnce(picture([1, 2, 3]));
    link.fetch = fetch;
    setActiveLink(link);
    await show(link);
    await tick();
    expect(uris()).toEqual([]);
    await fireEvent.press(screen.getByRole("imagebutton", { name: "shot" }));
    await tick();
    expect(fetch).toHaveBeenCalledTimes(2);
    expect(uris()).toContain("data:image/png;base64,AQID");
  });

  it("shows the pictures of a message of yours, and opens them", async () => {
    const link = heldLink({ session: session({ count: 1, entries: [{ type: "user", text: "this one", images: [{ name: "shot", url: "data:image/png;base64,AQID" }] }] }) });
    await show(link);
    expect(uris()).toEqual(["data:image/png;base64,AQID"]);
    await fireEvent.press(screen.getByRole("imagebutton", { name: "shot" }));
    await tick();
    expect(screen.getByRole("header", { name: "shot" })).toBeTruthy();
  });
});

describe("the changes", () => {
  it("opens the list from the header, a diff from the list, and goes back to the list", async () => {
    const link = heldLink({ session: session({ changes: { files: 1, added: 1, removed: 0 } }) });
    await show(link);
    await press("1 file changed");
    expect(link.sent.filter((m) => typeOf(m) === "changes")).toEqual([{ type: "changes", session: "a" }]);
    expect(screen.getByRole("header", { name: "Changes" })).toBeTruthy();
    await act(async () => link.set({ changes: [{ text: "fix", at: 0, files: [{ name: "a.ts", path: "src/a.ts", diffs: [[3, 0]], added: 1, removed: 0 }] }] }));
    await press(/^a\.ts/);
    expect(link.sent).toContainEqual({ type: "diff", session: "a", entry: 3, index: 0 });
    expect(screen.getByRole("header", { name: "a.ts" })).toBeTruthy();
    expect(screen.getByText("Loading…")).toBeTruthy();
    await act(async () =>
      link.set(reduce(link.getState(), { type: "diff", id: "a", entry: 3, index: 0, path: "src/a.ts", added: 1, removed: 0, lines: ["@@ -1 +1,2 @@", [" ", 1, "let a = 1;"], ["+", 2, "let b = 2;"]] })),
    );
    expect(screen.getByText("let b = 2;")).toBeTruthy();
    expect(screen.getByText("src/a.ts")).toBeTruthy();
    await press("All changes");
    expect(screen.getByRole("header", { name: "Changes" })).toBeTruthy();
    // Back on the list, it is asked for anew.
    expect(link.sent.filter((m) => typeOf(m) === "changes")).toHaveLength(2);
    // The scrim closes it; a screen reader does not reach the scrim.
    await fireEvent.press(screen.getByRole("button", { name: "Close", includeHiddenElements: true }));
    expect(screen.queryByRole("header", { name: "Changes" })).toBeNull();
    expect(link.sent).not.toContainEqual({ type: "close" });
  });

  it("opens from a turn's files and says when nothing changed", async () => {
    const entries = [
      { type: "user", text: "fix", elapsed_ms: 1000 },
      { type: "tool", title: "Edit", status: "completed", diffs: [{ path: "a.ts" }], added: 2, removed: 1 },
    ];
    const link = heldLink({ session: session({ count: 2, entries }) });
    await show(link);
    await press("1 file changed");
    await act(async () => link.set({ changes: [] }));
    await later();
    expect(screen.getByText("No files changed")).toBeTruthy();
  });
});

describe("the history under the changes", () => {
  const page = {
    entries: [
      { n: 2, at: 0, kind: "git", commits: ["abc"], files: 1 },
      { n: 1, at: 0, kind: "turn", turn: 3, agent: "claude", files: 2 },
    ],
    turns_open: 0,
    off: false,
  };

  it("lists the entries and asks before it takes one back", async () => {
    const asked = jest.spyOn(Alert, "alert").mockImplementation(() => {});
    const link = heldLink({ session: session({ changes: { files: 1, added: 1, removed: 0 } }) });
    await show(link);
    await press("1 file changed");
    // Asked for once the changes are in, under which it shows.
    await act(async () => link.set({ changes: [] }));
    expect(link.sent).toContainEqual({ type: "history", place: "p" });
    await act(async () => link.set({ history: { place: "p", ask: 1, page } }));
    expect(screen.getByRole("header", { name: "History" })).toBeTruthy();
    expect(screen.getByText("Turn 3 · 2 files")).toBeTruthy();
    await press("Undo: 1 commit");
    // Nothing is sent until the question is answered.
    expect(link.sent.filter((m) => typeOf(m) === "undo")).toEqual([]);
    const buttons = asked.mock.calls[0][2] ?? [];
    await act(async () => buttons.find((b) => b.text === "Undo")?.onPress?.());
    expect(link.sent).toContainEqual({ type: "undo", n: 2 });
    await act(async () => link.set({ history: { place: "p", ask: 1, page, undo: { ask: 2, n: 2, done: { files: 1, skipped: 0, pushed: false } } } }));
    expect(screen.getByText("Undone: 1 file put back")).toBeTruthy();
    // The rows are read again after it.
    expect(link.sent.filter((m) => typeOf(m) === "history")).toHaveLength(2);
    asked.mockRestore();
  });

  it("waits while a turn runs, and says why an older computer shows none", async () => {
    const link = heldLink({ session: session({ changes: { files: 1, added: 1, removed: 0 } }) });
    await show(link);
    await press("1 file changed");
    await act(async () => link.set({ changes: [], history: { place: "p", ask: 1, page: { ...page, turns_open: 1 } } }));
    expect(screen.getByText("A turn is running there. Undo when it ends.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Undo: 1 commit" }).props.accessibilityState.disabled).toBe(true);
    await act(async () => link.set({ history: { place: "p", ask: 1, error: "Update Arakun on the computer to see the history here." } }));
    expect(screen.getByText("The history could not be read")).toBeTruthy();
  });
});

describe("the changes in a wide window", () => {
  const one = (name: string, entry: number) => ({ name, path: `src/${name}`, diffs: [[entry, 0]], added: 1, removed: 0 });
  const wide = (width: number) =>
    act(async () => {
      const at = { width, height: 800, scale: 1, fontScale: 1 };
      Dimensions.set({ window: at, screen: at });
    });
  afterEach(() => wide(750));

  it("open next to the session with the first file's diff, and stay for the next session", async () => {
    await wide(1280);
    const link = heldLink({ session: session({ changes: { files: 2, added: 2, removed: 0 } }) });
    await show(link, true);
    await press("2 files changed");
    expect(screen.getByRole("button", { name: "2 files changed" })).toBeExpanded();
    await act(async () => link.set({ changes: [{ text: "fix", at: 0, files: [one("a.ts", 3), one("b.ts", 4)] }] }));
    expect(link.sent).toContainEqual({ type: "diff", session: "a", entry: 3, index: 0 });
    // The session is still there to answer in.
    expect(screen.getByLabelText(/^Message/)).toBeTruthy();
    await press("b.ts, src");
    expect(link.sent).toContainEqual({ type: "diff", session: "a", entry: 4, index: 0 });
    await act(async () => link.set({ session: session({ id: "b" }), changes: null }));
    await act(async () => router.replace({ pathname: "/s/[session]", params: { session: "b" } }));
    expect(link.sent).toContainEqual({ type: "changes", session: "b" });
    await press("Close the changes");
    expect(screen.queryByRole("header", { name: "Changes" })).toBeNull();
    // Escape closes it as well.
    await act(async () => link.set({ session: session({ id: "b", changes: { files: 2, added: 2, removed: 0 } }) }));
    await press("2 files changed");
    await fireEvent(screen.getByLabelText("Changes"), "keyDown", { nativeEvent: { key: "Escape" } });
    expect(screen.queryByRole("header", { name: "Changes" })).toBeNull();
  });

  it("open in the sheet when there is no room for both", async () => {
    await wide(1279);
    const link = heldLink({ session: session({ changes: { files: 1, added: 1, removed: 0 } }) });
    await show(link, true);
    await press("1 file changed");
    expect(screen.getByRole("header", { name: "Changes" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Close the changes" })).toBeNull();
  });
});

describe("the model and reasoning", () => {
  it("asks for the choices, shows the current one, and sends a pick", async () => {
    const link = heldLink({ session: session() });
    await show(link);
    await press("Model and reasoning");
    expect(link.sent).toContainEqual({ type: "settings", session: "a" });
    const settings = [{ key: "model", label: "Model", current: "opus", options: [{ id: "opus", name: "Opus" }, { id: "sonnet", name: "Sonnet", detail: "Faster" }] }];
    await act(async () => link.set({ settings }));
    expect(screen.getByRole("button", { name: "Opus" }).props.accessibilityState).toMatchObject({ selected: true });
    await press("Sonnet, Faster");
    expect(link.sent).toContainEqual({ type: "setting", session: "a", key: "model", value: "sonnet" });
    expect(screen.getByRole("button", { name: "Sonnet, Faster" }).props.accessibilityState).toMatchObject({ selected: true });
  });

  it("says so when the agent has offered nothing yet", async () => {
    const link = heldLink({ session: session() });
    await show(link);
    await press("Model and reasoning");
    await act(async () => link.set({ settings: [] }));
    expect(screen.getByText("This agent has not said what it offers yet. Try again in a moment.")).toBeTruthy();
  });
});

describe("tables and drawings", () => {
  it("opens a table full screen with every cell", async () => {
    const link = heldLink({ session: session({ count: 1, entries: [{ type: "agent", text: "| File | Lines |\n|---|---|\n| auth.ts | 42 |" }] }) });
    await show(link);
    await press("Open the table");
    const view = screen.getByLabelText("Table");
    expect(within(view).getByText("1 row · 2 columns")).toBeTruthy();
    expect(within(view).getByText("auth.ts")).toBeTruthy();
    await press("Close");
    expect(screen.queryByLabelText("Table")).toBeNull();
  });

  it("draws a chart from its block, shows its code, and opens it full screen", async () => {
    const link = heldLink({ session: session({ count: 1, entries: [{ type: "agent", text: "```chart\nMon: 3\nTue: 5\n```" }] }) });
    await show(link);
    const frame = screen.getByTestId("webview");
    expect(frame.props.source.html).toContain("dgsvg");
    expect(screen.getByText("Chart · 2 groups")).toBeTruthy();
    await press("Show the code");
    expect(screen.getByText("Mon: 3\nTue: 5")).toBeTruthy();
    await press("Show the chart");
    await press("Open the chart");
    expect(screen.getByRole("header", { name: "Chart" })).toBeTruthy();
    expect(screen.getAllByTestId("webview")).toHaveLength(2);
  });

  it("leaves a block that is no drawing as code", async () => {
    const link = heldLink({ session: session({ count: 1, entries: [{ type: "agent", text: "```chart\nnot a chart\n```" }] }) });
    await show(link);
    expect(screen.queryByTestId("webview")).toBeNull();
    expect(screen.getByText("not a chart")).toBeTruthy();
  });
});

describe("artifacts", () => {
  const entries = [{ type: "tool", title: "Write artifacts/report.html", status: "completed", artifact: "report.html" }];

  it("asks for the page, shows it in a web view of its own, and says why one did not come", async () => {
    const link = heldLink({ session: session({ count: 1, entries }) });
    await show(link);
    await press("Open artifact report.html");
    expect(link.sent).toContainEqual({ type: "artifact_page", place: "p", name: "report.html" });
    await later();
    expect(screen.getByText("Opening the artifact")).toBeTruthy();
    await act(async () => link.set({ artifact: { place: "p", name: "report.html", id: 1, title: "Report", html: "<h1>Hi</h1>" } }));
    expect(screen.getByRole("header", { name: "Report" })).toBeTruthy();
    expect(screen.getByTestId("webview").props.source).toEqual({ html: "<h1>Hi</h1>" });
    await act(async () => link.set({ artifact: { place: "p", name: "report.html", id: 1, error: "no such file" } }));
    expect(screen.getByText("Could not open the artifact: no such file")).toBeTruthy();
    await press("Close");
    expect(screen.queryByText("Could not open the artifact: no such file")).toBeNull();
  });

  it("says it is offline instead of opening", async () => {
    const link = heldLink({ session: session({ count: 1, entries }) });
    await show(link);
    await act(async () => link.set({ connected: false }));
    await press("Open artifact report.html");
    expect(lastToast()).toBe("Not connected. Try again once it reconnects.");
    expect(link.sent.filter((m) => typeOf(m) === "artifact_page")).toEqual([]);
  });
});

const subagentSession = () =>
  session({
    count: 2,
    entries: [
      { type: "user", text: "look into it" },
      { type: "tool", id: "call-1", title: "Explore", status: "completed" },
    ],
  });
const explore: Subagent = { id: "sub1", name: "Explore", task: "Find where the build breaks", state: "completed", started: 100, ended: 172, call: "call-1", host: null };
const subagentMessages = (link: HeldLink) => link.sent.filter((m) => typeOf(m) === "subagent");

describe("subagents", () => {
  it("leaves a Task row as it was when the computer sends no subagents", async () => {
    await show(heldLink({ session: subagentSession() }));
    expect(screen.getByRole("button", { name: "Explore, done" })).toBeTruthy();
    expect(screen.queryByText(/running in the background/)).toBeNull();
  });

  it("draws the subagent's card in place of its row: name, task, state and time", async () => {
    await show(heldLink({ session: subagentSession(), subagents: [explore] }));
    expect(screen.getByRole("button", { name: "Explore, Done. Open its transcript" })).toBeTruthy();
    expect(screen.getByText("Find where the build breaks")).toBeTruthy();
    expect(screen.getByText("Done · 1m 12s")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Explore, done" })).toBeNull();
  });

  it("says Needs you and what for while a subagent waits, and Working when the computer says no more", async () => {
    const waits = { ...explore, state: "running", ended: null, asks: "Run npm test" };
    await show(heldLink({ session: subagentSession(), subagents: [waits] }));
    expect(screen.getByRole("button", { name: "Explore, Needs you: Run npm test. Open its transcript" })).toBeTruthy();
    expect(screen.getByText(/^Needs you · /)).toBeTruthy();
    expect(screen.getByText("Run npm test")).toBeTruthy();
    expect(screen.queryByText("Find where the build breaks")).toBeNull();
  });

  it("shows a running subagent of an older computer, which sends no asks, as Working", async () => {
    await show(heldLink({ session: subagentSession(), subagents: [{ ...explore, state: "running", ended: null }] }));
    expect(screen.getByRole("button", { name: "Explore, Working. Open its transcript" })).toBeTruthy();
    expect(screen.getByText("Find where the build breaks")).toBeTruthy();
  });

  it("opens the transcript on a tap, follows it live, and goes back to the session", async () => {
    const link = heldLink({ session: subagentSession(), subagents: [explore] });
    await show(link);
    await press(/^Explore, Done/);
    expect(link.sent).toContainEqual({ type: "subagent", session: "a", subagent: "sub1" });
    expect(screen.getByLabelText("Explore")).toBeTruthy();
    expect(screen.getByText("Loading…")).toBeTruthy();

    // The computer sends its tail, then each change.
    const msg = { type: "subagent_entries" as const, id: "a", subagent: "sub1", from: 0, count: 1, entries: [{ type: "agent", text: "Found it in **lib.rs**" }] };
    await act(async () => link.set(reduce(link.getState(), msg)));
    expect(screen.getByText("lib.rs")).toBeTruthy();
    expect(screen.queryByText("Loading…")).toBeNull();
    // Read-only: no message box over a subagent.
    expect(within(screen.getByLabelText("Explore")).queryByLabelText(/^Message/)).toBeNull();

    await press("Back to the session");
    expect(screen.queryByText("lib.rs")).toBeNull();
    expect(subagentMessages(link).at(-1)).toEqual({ type: "subagent", session: "a" });
    expect(link.getState().subagent).toBeNull();
    // The session stays open under it.
    expect(link.sent).not.toContainEqual({ type: "close" });
  });

  it("keeps an open subagent's name, state and latest step when a resume gives it a new id", async () => {
    const link = heldLink({ session: subagentSession(), subagents: [explore] });
    await show(link);
    await press(/^Explore, Done/);
    const resumed = { ...explore, id: "sub1:generation:2", earlier: ["sub1"], state: "running", ended: null };
    await act(async () => link.set(reduce(link.getState(), { type: "subagents", id: "a", subagents: [resumed] })));
    expect(within(screen.getByLabelText("Explore")).getByText(/^Working · /)).toBeTruthy();
    expect(link.getState().subagent?.id).toBe("sub1");
  });

  it("asks for a subagent's older entries", async () => {
    const link = heldLink({ session: subagentSession(), subagents: [explore] });
    await show(link);
    await press(/^Explore, Done/);
    const entries = [{ type: "notice", text: "n80" }];
    await act(async () => link.set(reduce(link.getState(), { type: "subagent_entries", id: "a", subagent: "sub1", from: 80, count: 81, entries })));
    await press("Load 80 earlier");
    expect(link.sent).toContainEqual({ type: "entries", session: "a", subagent: "sub1", from: 30, to: 80 });
  });

  it("says how many subagents run on in the background once the turn is over", async () => {
    const running = { ...explore, state: "running", ended: null };
    const link = heldLink({ session: subagentSession(), subagents: [running, { ...running, id: "sub2", call: "call-2" }] });
    await show(link);
    expect(screen.getByText("2 subagents running in the background")).toBeTruthy();
    await act(async () => link.set({ session: { ...link.getState().session!, status: "working" } }));
    expect(screen.queryByText(/running in the background/)).toBeNull();
  });
});

describe("a subagent card's details", () => {
  it("runs its clock until it ends", () => {
    expect(ranFor({ ...explore, state: "running", ended: null }, 128)).toBe("28s");
    expect(ranFor(explore, 9999)).toBe("1m 12s");
  });

  it("takes the latest step from the open transcript, else the calls made under it", () => {
    const entries = [
      { type: "tool", id: "t1", title: "Read lib.rs", parent: "call-1" },
      { type: "tool", id: "t2", title: "Not its own", parent: "call-9" },
    ];
    expect(latestStep(explore, entries, null)).toBe("Read lib.rs");
    const open = { id: "sub1", loaded: true, count: 2, from: 0, entries: [{ type: "tool", command: "cargo build" }, { type: "thought", text: "hm" }] };
    expect(latestStep(explore, entries, open)).toBe("Thinking");
    expect(latestStep(explore, [], null)).toBe("");
    // Opened under the id it had before a resume.
    expect(latestStep({ ...explore, id: "sub1:generation:2", earlier: ["sub1"] }, entries, open)).toBe("Thinking");
  });
});
