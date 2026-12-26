/**
 * @jest-environment ./src/lib/page-environment.js
 */
import { Stack } from "expo-router";
import { act, fireEvent, renderRouter, screen } from "expo-router/testing-library";
import { Text } from "react-native";

import { LinkContext } from "../lib/link";
import type { OptionsMessage, Place } from "../lib/model";
import { agentMark, projectLine } from "../lib/places";
import { heldLink, type HeldLink } from "./demo";
import { NewSession } from "./NewSession";
import { SEARCH_FROM } from "./PlusButton";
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
    // Each setting is one row with its value; its choices open in a sheet and a pick closes it.
    await press("Project, web");
    await press("api");
    expect(last(link)).toEqual({ type: "options", env: "/w/api", agent: "codex" });
    await press("Agent, Codex");
    await press("Droid");
    expect(last(link)).toEqual({ type: "options", env: "/w/api", agent: "droid" });
    await act(async () => link.set({ options: models }));
    await press("Model, One");
    await press("Two");
    expect(screen.getByRole("button", { name: "Model, Two" })).toBeTruthy();
    await fireEvent.changeText(screen.getByLabelText("First message"), "Fix the login");
    await press("Start session");
    expect(last(link)).toEqual({ type: "start", env: "/w/api", agent: "droid", text: "Fix the login", settings: [["modelId", "m2"]] });
    expect(localStorage.getItem("arakun.place")).toBe("/w/api");
    expect(screen.getByRole("button", { name: "Starting…" })).toBeDisabled();
  });

  it("offers only the agents the computer lists for the folder, and the one picked", async () => {
    const link = heldLink({ places });
    await show(link, "/new");
    await press("Project, web");
    await press("api");
    await press("Agent, Codex");
    expect(screen.getByRole("button", { name: "Devin" })).toBeTruthy();
    await act(async () => link.set({ options: { type: "options", env: "/w/api", agent: "codex", settings: [], agents: ["claude"] } }));
    const chips = ["Claude Code", "Droid", "OpenCode", "Codex", "Devin", "Cursor", "Antigravity"].filter((name) => screen.queryByRole("button", { name }));
    expect(chips).toEqual(["Claude Code", "Codex"]);
  });

  it("starts on the place used last, with its agent", async () => {
    localStorage.setItem("arakun.place", "/w/api");
    await show(heldLink({ places }), "/new");
    expect(screen.getByRole("button", { name: "Project, api" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Agent, Codex" })).toBeTruthy();
  });

  it("picks another branch of the project", async () => {
    localStorage.setItem("arakun.place", "/w/api");
    const link = heldLink({ places });
    await show(link, "/new");
    await press("Branch, api");
    await press("fix");
    expect(last(link)).toEqual({ type: "options", env: "/w/api-fix", agent: "claude" });
    expect(screen.getByRole("button", { name: "Branch, fix" })).toBeTruthy();
  });

  it("says the one project and the one branch without offering a choice", async () => {
    await show(heldLink({ places: places.slice(0, 1) }), "/new");
    // The project's own folder: both rows say "web".
    expect(screen.getAllByText("web")).toHaveLength(2);
    expect(screen.queryByRole("button", { name: /^Project/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /^Branch/ })).toBeNull();
  });

  it("names the agent in the message box, which comes with the cursor", async () => {
    localStorage.setItem("arakun.place", "/w/api");
    await show(heldLink({ places }), "/new");
    const box = screen.getByLabelText("First message");
    expect(box.props.placeholder).toBe("What should Codex do?");
    expect(box.props.autoFocus).toBe(true);
  });

  it("waits for the computer's projects", async () => {
    jest.useFakeTimers();
    try {
      const link = heldLink();
      await show(link, "/new");
      await act(async () => jest.advanceTimersByTime(500));
      expect(screen.getByText("Reading projects")).toBeTruthy();
      await act(async () => link.set({ places }));
      expect(screen.getByRole("button", { name: "Project, web" })).toBeTruthy();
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
  it("says what runs in a project, or when its last session was", () => {
    const at = 1_765_900_000;
    expect(projectLine({ working: 2, updated: at, places: [places[0]] }, at)).toBe("2 working");
    expect(projectLine({ working: 0, updated: at - 3600, places: [places[0], places[0]] }, at)).toBe("Last session 1h ago · 2 branches");
    expect(projectLine({ working: 0, updated: at - 5, places: [places[0]] }, at)).toBe("Last session just now");
    expect(projectLine({ working: 0, updated: 0, places: [places[0]] }, at)).toBe("No sessions yet");
    expect(agentMark("Claude Code")).toBe("CC");
    expect(agentMark("Codex")).toBe("Co");
  });

  it("has a box to find a project in once there are many", async () => {
    const many = Array.from({ length: SEARCH_FROM }, (_, i) => ({ path: `/w/p${i}`, project: `p${i}`, env: `p${i}`, agent: "claude" }));
    await show(heldLink({ places: many }));
    await press("New session");
    await fireEvent.changeText(screen.getByLabelText("Search projects"), "p3");
    expect(screen.getByRole("button", { name: /^p3,/ })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^p4,/ })).toBeNull();
    await fireEvent.changeText(screen.getByLabelText("Search projects"), "nothing");
    expect(screen.getByText("No projects match “nothing”")).toBeTruthy();
  });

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
    // One project, one branch: their chips say so and open nothing.
    expect(screen.getByLabelText("Project, web")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Project, web" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Branch, web" })).toBeNull();
  });

  it("says the agent's model on its chip once the computer names it", async () => {
    const link = heldLink({ places: places.slice(0, 1) });
    await show(link);
    await press("New session");
    await act(async () => link.set({ options: { ...models, env: "/w/web", agent: "claude" } }));
    expect(screen.getByRole("button", { name: "Agent, Claude Code · One" })).toBeTruthy();
  });

  it("goes back to the projects from the project's chip", async () => {
    await show(heldLink({ places }));
    await press("New session");
    await press(/^api,/);
    await press("Project, api");
    expect(screen.getByText("Which project?")).toBeTruthy();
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

  it("is off while no computer is connected", async () => {
    await show(heldLink({ places, connected: false }));
    expect(screen.getByRole("button", { name: "New session" })).toBeDisabled();
  });
});
