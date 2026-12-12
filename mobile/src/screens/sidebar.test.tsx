import { fireEvent, renderRouter, screen } from "expo-router/testing-library";
import { Text } from "react-native";

import { LinkContext } from "../lib/link";
import type { LinkState } from "../lib/model";
import { heldLink, type HeldLink } from "./demo";
import { Sidebar } from "./Sidebar";
import { testAccount } from "./test-account";

// The sidebar of a wide window (ARAKUN-1286): the computer, the places, New
// session, and the live sessions grouped as the page's sidebar has them.

const { Provider: NoAccount } = testAccount({}, null);

const now = Math.floor(Date.now() / 1000);
const row = (id: string, status: string, over = {}) => ({ id, title: `t-${id}`, agent: "claude", status, project: "web", updated: now - 120, ...over });
const inbox = [row("a", "working"), row("c", "needs_input", { asks: { kind: "permission", text: "rm x" } }), row("d", "error"), row("e", "idle")] as LinkState["inbox"];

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

describe("the sidebar", () => {
  it("groups what needs you, what works and what is done", async () => {
    await show(heldLink({ inbox, host: "mbp", connected: true }));
    expect(headers()).toEqual(["Needs you", "Working", "Done"]);
    expect(screen.getByRole("button", { name: /^t-c, Needs you/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: /^t-e, Done/ })).toBeTruthy();
  });

  it("says how many need you on Sessions, and names the computer", async () => {
    await show(heldLink({ inbox, host: "mbp", connected: true }));
    expect(screen.getByRole("button", { name: "Sessions, 2 need you" })).toBeTruthy();
    expect(screen.getByText("mbp")).toBeTruthy();
    expect(screen.getByText("Online")).toBeTruthy();
  });

  it("opens a session in the pane and lights it, and Sessions with it", async () => {
    await show(heldLink({ inbox, host: "mbp", connected: true }));
    await fireEvent.press(screen.getByRole("button", { name: /^t-a,/ }));
    expect(screen.getByText("a session")).toBeTruthy();
    expect(screen.getByRole("button", { name: /^t-a,/ }).props.accessibilityState).toMatchObject({ selected: true });
    expect(screen.getByRole("button", { name: /^Sessions/ }).props.accessibilityState).toMatchObject({ selected: true });
  });

  it("goes to a place", async () => {
    await show(heldLink({ inbox, host: "mbp", connected: true }));
    await fireEvent.press(screen.getByRole("button", { name: "Plan limits" }));
    expect(screen.getByText("plan limits")).toBeTruthy();
  });

  it("says there are no sessions yet", async () => {
    await show(heldLink({ inbox: [], host: "mbp", connected: true }));
    expect(screen.getByText("No sessions yet")).toBeTruthy();
  });
});
