/**
 * @jest-environment ./src/lib/page-environment.js
 */
import { Stack } from "expo-router";
import { act, fireEvent, renderRouter, screen } from "expo-router/testing-library";
import { Text } from "react-native";

import { LinkContext } from "../lib/link";
import type { OptionsMessage, Place } from "../lib/model";
import { heldLink, type HeldLink } from "./demo";
import { NewSession } from "./NewSession";
import { SessionList } from "./SessionList";
import { testAccount } from "./test-account";

// The list has the account button; these tests have no account.
const { Provider: NoAccount } = testAccount({}, null);

// The scenarios of phone/src/routes/new.test.tsx. Photos wait for the photo
// picker (ARAKUN-1045); the keyboard's menu and the history steps are the
// page's, and come with the web export (ARAKUN-1047).

const places: Place[] = [
  { path: "/w/web", project: "web", env: "web", agent: "claude" },
  { path: "/w/api", project: "api", env: "api", agent: "codex" },
  { path: "/w/api-fix", project: "api", env: "fix", branch: "fix", agent: "claude" },
];

const models: OptionsMessage = {
  type: "options",
  env: "/w/api",
  agent: "droid",
  settings: [
    {
      key: "modelId",
      label: "Model",
      current: "m1",
      options: [
        { id: "m1", name: "One" },
        { id: "m2", name: "Two" },
      ],
    },
  ],
};

const g = globalThis as { RELAY?: unknown };
beforeEach(() => {
  localStorage.clear();
  // As relay.js keeps a key as it is on the computer's own server.
  g.RELAY = { scoped: (key: string) => key };
});
afterEach(() => {
  delete g.RELAY;
});

/** The app's routes over `link`, at `url`. */
function show(link: HeldLink, url = "/") {
  return renderRouter(
    {
      _layout: () => (
        <NoAccount>
          <LinkContext.Provider value={link}>
            <Stack screenOptions={{ headerShown: false }} />
          </LinkContext.Provider>
        </NoAccount>
      ),
      index: SessionList,
      new: NewSession,
      "s/[session]": () => <Text>a session</Text>,
    },
    { initialUrl: url },
  );
}

const last = (link: HeldLink) => link.sent[link.sent.length - 1];
const press = (name: string | RegExp) => fireEvent.press(screen.getByRole("button", { name }));
// The sheet's heading; a closed sheet draws nothing.
const sheetOpen = () => screen.queryByRole("header", { name: "New session" }) !== null;
const closeSheet = () => fireEvent.press(screen.getByRole("button", { name: "Close", includeHiddenElements: true }));

describe("new session", () => {
  it("sends the start message for the project, agent and model picked, and keeps the place", async () => {
    const link = heldLink({ places });
    await show(link, "/new");
    await press("api");
    expect(last(link)).toEqual({ type: "options", env: "/w/api", agent: "codex" });
    await press("Droid");
    expect(last(link)).toEqual({ type: "options", env: "/w/api", agent: "droid" });
    await act(async () => link.set({ options: models }));
    await press("Two");
    await fireEvent.changeText(screen.getByLabelText("First message"), "Fix the login");
    await press("Start session");
    expect(last(link)).toEqual({ type: "start", env: "/w/api", agent: "droid", text: "Fix the login", settings: [["modelId", "m2"]] });
    expect(localStorage.getItem("arakun.place")).toBe("/w/api");
    expect(screen.getByRole("button", { name: "Starting…" })).toBeDisabled();
  });

  it("offers only the agents the computer lists for the folder, and the one picked", async () => {
    const link = heldLink({ places });
    await show(link, "/new");
    await press("api");
    expect(screen.getByRole("button", { name: "Devin" })).toBeTruthy();
    await act(async () => link.set({ options: { type: "options", env: "/w/api", agent: "codex", settings: [], agents: ["claude"] } }));
    const chips = ["Claude Code", "Droid", "OpenCode", "Codex", "Devin", "Cursor", "Antigravity"].filter((name) => screen.queryByRole("button", { name }));
    expect(chips).toEqual(["Claude Code", "Codex"]);
  });

  it("starts on the place used last, with its agent", async () => {
    localStorage.setItem("arakun.place", "/w/api");
    await show(heldLink({ places }), "/new");
    expect(screen.getByRole("button", { name: "api" })).toBeSelected();
    expect(screen.getByRole("button", { name: "Codex" })).toBeSelected();
  });

  it("waits for the computer's projects", async () => {
    jest.useFakeTimers();
    try {
      const link = heldLink();
      await show(link, "/new");
      await act(async () => jest.advanceTimersByTime(500));
      expect(screen.getByText("Reading projects")).toBeTruthy();
      await act(async () => link.set({ places }));
      expect(screen.getByRole("button", { name: "web" })).toBeSelected();
    } finally {
      jest.useRealTimers();
    }
  });

  it("can send again after the computer refused the start", async () => {
    const link = heldLink({ places });
    await show(link, "/new");
    await fireEvent.changeText(screen.getByLabelText("First message"), "Go");
    await press("Start session");
    await act(async () => link.emit({ type: "error", message: "No such place" }));
    expect(screen.getByRole("button", { name: "Start session" })).not.toBeDisabled();
  });

  it("shows the session in its place once it started", async () => {
    const link = heldLink({ places });
    const router = await show(link, "/new");
    await fireEvent.changeText(screen.getByLabelText("First message"), "Go");
    await press("Start session");
    await act(async () => link.emit({ type: "started", id: "z" }));
    expect(router.getPathname()).toBe("/s/z");
  });
});

describe("the + over the list", () => {
  it("asks which project, then starts there from the quick sheet", async () => {
    const link = heldLink({ places });
    await show(link);
    await press("New session");
    expect(screen.getByText("Which project?")).toBeTruthy();
    await press(/^api,/);
    expect(last(link)).toEqual({ type: "options", env: "/w/api", agent: "codex" });
    await fireEvent.changeText(screen.getByPlaceholderText("What should Codex do?"), "Add a test");
    await press("Start");
    expect(last(link)).toEqual({ type: "start", env: "/w/api", agent: "codex", text: "Add a test", settings: [] });
    expect(localStorage.getItem("arakun.place")).toBe("/w/api");
  });

  it("closes the sheet and shows the session over the list once it started", async () => {
    const link = heldLink({ places: places.slice(0, 1) });
    const router = await show(link);
    await press("New session");
    await fireEvent.changeText(screen.getByLabelText("First message"), "Go");
    await press("Start");
    await act(async () => link.emit({ type: "started", id: "z" }));
    expect(router.getPathname()).toBe("/s/z");
    expect(sheetOpen()).toBe(false);
  });

  it("lists the folder's agents in the quick sheet", async () => {
    const link = heldLink({ places: places.slice(0, 1) });
    await show(link);
    await press("New session");
    await act(async () => link.set({ options: { type: "options", env: "/w/web", agent: "claude", settings: [], agents: ["claude", "devin"] } }));
    await press(/^Agent, Claude Code/);
    expect(screen.getByRole("button", { name: "Devin" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Codex" })).toBeNull();
  });

  it("goes straight to the quick sheet with one project", async () => {
    await show(heldLink({ places: places.slice(0, 1) }));
    await press("New session");
    expect(screen.queryByText("Which project?")).toBeNull();
    expect(screen.getByPlaceholderText("What should Claude Code do?")).toBeTruthy();
  });

  it("picks another branch of the project in the quick sheet", async () => {
    const link = heldLink({ places });
    await show(link);
    await press("New session");
    await press(/^api,/);
    await press("Branch, api");
    await press(/^fix,/);
    expect(last(link)).toEqual({ type: "options", env: "/w/api-fix", agent: "claude" });
  });

  it("takes what is written to the full form with More options", async () => {
    const router = await show(heldLink({ places: places.slice(0, 1) }));
    await press("New session");
    await fireEvent.changeText(screen.getByPlaceholderText("What should Claude Code do?"), "Half a thought");
    await press("More options");
    expect(router.getPathname()).toBe("/new");
    expect(screen.getByLabelText("First message").props.value).toBe("Half a thought");
  });

  it("opens a menu of the places on a hold, to start in one or reach the full form", async () => {
    const link = heldLink({ places });
    const router = await show(link);
    await fireEvent(screen.getByRole("button", { name: "New session" }), "longPress");
    const items = screen.getAllByRole("button").map((b) => String(b.props.accessibilityLabel));
    expect(items).toEqual(expect.arrayContaining(["New in web, web · Claude Code", "New in api, api · Codex", "More options, Agent, model and reasoning"]));
    await press(/^New in api/);
    expect(screen.getByPlaceholderText("What should Codex do?")).toBeTruthy();
    await closeSheet();
    await fireEvent(screen.getByRole("button", { name: "New session" }), "longPress");
    await press(/^More options/);
    expect(router.getPathname()).toBe("/new");
  });

  it("closes from outside the sheet", async () => {
    await show(heldLink({ places }));
    await press("New session");
    expect(sheetOpen()).toBe(true);
    await closeSheet();
    expect(sheetOpen()).toBe(false);
  });

  it("wakes a sleeping cloud environment for the start, and keeps the text when it will not wake", async () => {
    const link = heldLink({ places, connected: false, pcOffline: 5, wakes: true });
    const held: unknown[] = [];
    link.wake = jest.fn((m) => {
      held.push(m);
      return true;
    });
    await show(link, "/new");
    await fireEvent.changeText(screen.getByLabelText("First message"), "Go");
    await press("Start session");
    expect(held).toEqual([{ type: "start", env: "/w/web", agent: "claude", text: "Go", settings: [] }]);
    expect(link.sent.filter((m) => (m as { type: string }).type === "start")).toEqual([]);
    await act(async () => link.set({ waking: true }));
    expect(screen.getByRole("button", { name: "Waking…" })).toBeDisabled();
    await act(async () => {
      link.set({ waking: false, wakeRefused: "This month's 20 cloud hours are used up." });
      link.emit({ type: "wake-refused", message: "This month's 20 cloud hours are used up." });
    });
    expect(screen.getByRole("button", { name: "Start session" })).not.toBeDisabled();
    expect(screen.getByLabelText("First message").props.value).toBe("Go");
  });

  it("can press Start again when the wake takes too long", async () => {
    const link = heldLink({ places, connected: false, pcOffline: 5, wakes: true });
    link.wake = jest.fn(() => true);
    await show(link, "/new");
    await fireEvent.changeText(screen.getByLabelText("First message"), "Go");
    await press("Start session");
    await act(async () => link.emit({ type: "wake-late" }));
    expect(screen.getByRole("button", { name: "Start session" })).not.toBeDisabled();
  });

  it("offers + on a cloud environment asleep, which wakes for the start", async () => {
    await show(heldLink({ places, connected: false, pcOffline: 5, wakes: true }));
    expect(screen.getByRole("button", { name: "New session" })).not.toBeDisabled();
  });

  it("is off while no computer is connected", async () => {
    await show(heldLink({ places, connected: false }));
    expect(screen.getByRole("button", { name: "New session" })).toBeDisabled();
  });
});
