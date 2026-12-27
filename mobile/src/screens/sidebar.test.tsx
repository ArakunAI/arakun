import { act, fireEvent, renderRouter, screen } from "expo-router/testing-library";
import { Text } from "react-native";

import { LinkContext } from "../lib/link";
import type { LinkState } from "../lib/model";
import { resetListPrefs } from "../lib/listPrefs";
import { heldLink, type HeldLink } from "./demo";
import { SideContext } from "./pane";
import { Sidebar } from "./Sidebar";
import { testAccount } from "./test-account";
import { WideHome } from "./WideHome";

// The sidebar of a wide window: the computer, New session, search and every
// session in groups, and the pane next to it with none open.

const { Provider: NoAccount } = testAccount({}, null);

const now = Math.floor(Date.now() / 1000);
const row = (id: string, status: string, over = {}) => ({ id, title: `t-${id}`, agent: "claude", status, project: "web", updated: now - 120, ...over });
const inbox = [row("a", "working"), row("c", "needs_input", { asks: { kind: "permission", text: "rm x" } }), row("d", "error"), row("e", "idle")] as LinkState["inbox"];
const old = row("old", "idle", { updated: now - 10 * 24 * 3600 }) as LinkState["inbox"][number];

async function show(link: HeldLink, initialUrl = "/") {
  const withBar = (screenText: string) =>
    function Screen() {
      return (
        <NoAccount>
          <LinkContext.Provider value={link}>
            <Sidebar />
            <Text>{screenText}</Text>
          </LinkContext.Provider>
        </NoAccount>
      );
    };
  return renderRouter(
    { index: withBar("the list"), usage: withBar("plan limits"), "s/[session]": withBar("a session") },
    { initialUrl },
  );
}

const headers = () => screen.getAllByRole("header").map((h) => h.props.children);

beforeEach(resetListPrefs);

describe("the sidebar", () => {
  it("groups what needs you, what works and what is done", async () => {
    await show(heldLink({ inbox, host: "mbp", connected: true }));
    expect(headers()).toEqual(["Needs you · 2", "Working", "Done"]);
    expect(screen.getByRole("button", { name: /^t-c, Needs you, Run: rm x/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: /^t-d, Failed · Claude Code · web/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: /^t-e, Done/ })).toBeTruthy();
  });

  it("narrows to a project, and still shows what needs you in another", async () => {
    const rows = [row("a", "working"), row("b", "idle", { project: "api" }), row("c", "needs_input"), row("f", "idle", { settled: true })] as LinkState["inbox"];
    await show(heldLink({ inbox: rows, host: "mbp", connected: true }));
    // An archived session is in no list.
    expect(screen.queryByRole("button", { name: /^t-f,/ })).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: "Projects, All projects" }));
    await fireEvent.press(screen.getByRole("button", { name: /^api, 1/ }));
    expect(screen.queryByRole("button", { name: /^t-a,/ })).toBeNull();
    expect(screen.getByRole("button", { name: /^t-b,/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: /^t-c,/ })).toBeTruthy();
  });

  it("folds a swarm's workers under their captain, and leaves one that asks its own row", async () => {
    const swarm = [
      row("cap", "idle", { captain: true }),
      row("w1", "working", { opener: "cap" }),
      row("w2", "needs_input", { opener: "cap", asks: { kind: "permission", text: "npm test" } }),
      row("w3", "idle", { opener: "w1" }),
      row("lone", "working", { captain: true }),
    ] as LinkState["inbox"];
    await show(heldLink({ inbox: swarm, host: "mbp", connected: true }));
    // The captain rests, and counts as working until its workers have finished.
    expect(headers()).toEqual(["Needs you · 1", "Working"]);
    expect(screen.getByRole("button", { name: "t-cap, Working, 3 workers · 1 needs you · 1 working · Claude Code · web" })).toBeTruthy();
    expect(screen.getByRole("button", { name: /^t-w2, Needs you, Run: npm test/ })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^t-w1,/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /^t-w3,/ })).toBeNull();
    // A captain with no worker yet says so.
    expect(screen.getByRole("button", { name: "t-lone, Working, Captain, Claude Code · web" })).toBeTruthy();
    // A search finds a worker on a row of its own.
    await fireEvent.changeText(screen.getByLabelText("Search sessions"), "t-w1");
    expect(screen.getByRole("button", { name: /^t-w1, Working/ })).toBeTruthy();
  });

  it("keeps a pinned session under Pinned", async () => {
    await show(heldLink({ inbox, host: "mbp", connected: true }));
    await fireEvent(screen.getByRole("button", { name: /^t-e,/ }), "longPress");
    await fireEvent.press(screen.getByRole("button", { name: /^Pin to the top/ }));
    expect(headers()).toEqual(["Needs you · 2", "Pinned", "Working"]);
  });

  it("says where a session runs and what it changed", async () => {
    const one = [row("a", "working", { env: "env/otter", added: 24, removed: 6 })] as LinkState["inbox"];
    await show(heldLink({ inbox: one, host: "mbp", connected: true }));
    expect(screen.getByRole("button", { name: "t-a, Working, Claude Code · web · env/otter, 24 lines added, 6 removed" })).toBeTruthy();
  });

  it("opens a session in the pane and lights it", async () => {
    await show(heldLink({ inbox, host: "mbp", connected: true }));
    await fireEvent.press(screen.getByRole("button", { name: /^t-a,/ }));
    expect(screen.getByText("a session")).toBeTruthy();
    expect(screen.getByRole("button", { name: /^t-a,/ }).props.accessibilityState).toMatchObject({ selected: true });
  });

  it("finds sessions, the old ones too, and says when there are none", async () => {
    await show(heldLink({ inbox: [...inbox, old], host: "mbp", connected: true }));
    expect(screen.queryByRole("button", { name: /^t-old/ })).toBeNull();
    const search = screen.getByLabelText("Search sessions");
    await fireEvent.changeText(search, "t-old");
    expect(screen.getByRole("button", { name: /^t-old/ })).toBeTruthy();
    expect(headers()).toEqual(["Done"]);
    await fireEvent.changeText(search, "nothing");
    expect(screen.getByText("No sessions match “nothing”")).toBeTruthy();
  });

  it("unfolds the older sessions in place", async () => {
    await show(heldLink({ inbox: [...inbox, old], host: "mbp", connected: true }));
    await fireEvent.press(screen.getByRole("button", { name: "Show 1 older" }));
    expect(screen.getByRole("button", { name: /^t-old/ })).toBeTruthy();
    await fireEvent.press(screen.getByRole("button", { name: "Show fewer" }));
    expect(screen.queryByRole("button", { name: /^t-old/ })).toBeNull();
  });

  it("offers to reconnect under the computer's name", async () => {
    const link = heldLink({ inbox, host: "mbp", connected: true });
    const retry = jest.spyOn(link, "retryNow");
    await show(link);
    await fireEvent.press(screen.getByRole("button", { name: "mbp, Online. Computers" }));
    await fireEvent.press(screen.getByRole("button", { name: "Reconnect" }));
    expect(retry).toHaveBeenCalled();
  });

  it("goes to a place", async () => {
    await show(heldLink({ inbox, host: "mbp", connected: true }));
    await fireEvent.press(screen.getByRole("button", { name: "Plan limits" }));
    expect(screen.getByText("plan limits")).toBeTruthy();
  });

  it("says there are no sessions yet, but only once the computer was heard", async () => {
    const link = heldLink({ inbox: [], host: "", connected: true });
    await show(link);
    expect(screen.queryByText("No sessions yet")).toBeNull();
    await act(async () => link.set({ host: "mbp" }));
    expect(screen.getByText("No sessions yet")).toBeTruthy();
  });
});

describe("the pane with no session open", () => {
  const places = [{ path: "/w/web", project: "web", env: "web", agent: "claude" }];
  const home = (link: HeldLink) => {
    const Home = () => (
      <NoAccount>
        <LinkContext.Provider value={link}>
          <SideContext.Provider value>
            <WideHome />
          </SideContext.Provider>
        </LinkContext.Provider>
      </NoAccount>
    );
    return renderRouter({ index: Home, "s/[session]": () => <Text>a session</Text> }, { initialUrl: "/" });
  };

  it("opens what needs you on the way in", async () => {
    const link = heldLink({ inbox, host: "mbp", connected: true, places });
    await home(link);
    expect(screen.getByText("a session")).toBeTruthy();
    expect(link.sent).toContainEqual({ type: "open", session: "c" });
  });

  it("starts a session, and leaves a message being written alone when one needs you", async () => {
    const link = heldLink({ inbox: [inbox[0]], host: "mbp", connected: true, places });
    await home(link);
    await fireEvent.changeText(screen.getByLabelText("First message"), "Fix it");
    await act(async () => link.set({ inbox }));
    expect(screen.getByLabelText("First message").props.value).toBe("Fix it");
    await fireEvent.press(screen.getByRole("button", { name: "Start session" }));
    expect(link.sent).toContainEqual(expect.objectContaining({ type: "start", env: "/w/web", agent: "claude", text: "Fix it" }));
  });

  it("starts nothing while the computer is away", async () => {
    await home(heldLink({ inbox: [inbox[0]], host: "mbp", connected: false, places }));
    await fireEvent.changeText(screen.getByLabelText("First message"), "Fix it");
    expect(screen.getByRole("button", { name: "Start session" })).toBeDisabled();
  });
});
