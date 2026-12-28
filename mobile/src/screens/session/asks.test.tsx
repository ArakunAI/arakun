/**
 * @jest-environment ./src/lib/page-environment.js
 */
import { Stack } from "expo-router";
import { act, fireEvent, renderRouter, screen } from "expo-router/testing-library";
import { AccessibilityInfo, Text } from "react-native";

import approval from "../../../test/automations/approval.json";

import { LinkContext } from "../../lib/link";
import type { Session } from "../../lib/model";
import { lastToast, toast } from "../../ui";
import { heldLink, type HeldLink } from "../demo";
import { testAccount } from "../test-account";
import { SessionScreen } from "./SessionScreen";

// The permission scenarios of phone/src/routes/session.test.tsx, with the
// question and the secret answered the same way. The page's widths and
// scrolling are its own.

const session = (over: Partial<Session> = {}): Session => ({
  loaded: true,
  id: "a",
  title: "Fix the build",
  agent: "claude",
  status: "needs_input",
  count: 0,
  from: 0,
  entries: [],
  permission: null,
  question: null,
  place: "p",
  ...over,
});

const permission = (id = "t1") => ({
  tool_call_id: id,
  title: "ls",
  options: [
    { id: "yes", name: "Allow", kind: "allow_once" },
    { id: "no", name: "Deny", kind: "reject_once" },
  ],
});

const g = globalThis as { RELAY?: unknown };
beforeEach(() => {
  localStorage.clear();
  g.RELAY = { scoped: (key: string) => key };
  toast("");
});
let shown: Awaited<ReturnType<typeof renderRouter>> | null = null;
afterEach(async () => {
  await shown?.unmount();
  shown = null;
  jest.useRealTimers();
  jest.restoreAllMocks();
  delete g.RELAY;
});

async function show(link: HeldLink) {
  // Nobody is signed in: the secret card still answers.
  const { Provider } = testAccount({}, null);
  shown = await renderRouter(
    {
      _layout: () => (
        <Provider>
          <LinkContext.Provider value={link}>
            <Stack screenOptions={{ headerShown: false }} />
          </LinkContext.Provider>
        </Provider>
      ),
      index: () => <Text>the list</Text>,
      "s/[session]": SessionScreen,
    },
    { initialUrl: "/s/a" },
  );
  return shown;
}

const answers = (link: HeldLink) => link.sent.filter((m) => ["permission", "answer", "skip_question", "secret"].includes((m as { type: string }).type));
const press = (name: string) => fireEvent.press(screen.getByRole("button", { name }));
const asked = () => screen.queryByRole("button", { name: /^Asks permission/ });

describe("what the session asks", () => {
  it("answers a permission and hides the card", async () => {
    const link = heldLink({ session: session({ permission: permission() }) });
    await show(link);
    await press("Deny");
    expect(link.sent).toContainEqual({ type: "permission", session: "a", option: "no" });
    expect(asked()).toBeNull();
    expect(lastToast()).toBe("Deny");
  });

  it("allows after the hold and says so", async () => {
    const link = heldLink({ session: session({ permission: permission() }) });
    await show(link);
    const hold = screen.getByRole("button", { name: "Hold to allow, or press twice" });
    await fireEvent(hold, "pressIn");
    await act(async () => void jest.advanceTimersByTime(1000));
    expect(link.sent).toContainEqual({ type: "permission", session: "a", option: "yes" });
    expect(lastToast()).toBe("Allow ✓");
    expect(asked()).toBeNull();
  });

  // The card core writes (core/src/phone/automations.rs), under the text older apps show.
  const automation = (id = "arakun-automation-1") => ({
    tool_call_id: id,
    title: "all of it as text",
    options: [
      { id: "_arakun/automation-allow", name: "Allow", kind: "allow_once" },
      { id: "_arakun/automation-decline", name: "Don't allow", kind: "reject_once" },
    ],
    automation: approval,
  });

  it("shows all an automation would do, scrolling when long, and says it in one line", async () => {
    const say = jest.spyOn(AccessibilityInfo, "announceForAccessibility").mockImplementation(() => {});
    await show(heldLink({ session: session({ permission: automation() }) }));
    for (const text of ["Claude Code wants to add an automation", "Fix failing checks", "WHEN", "DO", "THEN", "Accept edits", approval.note]) expect(screen.getByText(text)).toBeOnTheScreen();
    const prompt = screen.getByText("Ask Claude Code: Read the log.\nFix the cause and push.", { normalizer: (t) => t });
    expect(prompt.props.numberOfLines).toBeUndefined();
    expect(screen.queryByText("all of it as text")).toBeNull();
    expect(say).toHaveBeenCalledWith("Asks permission: Claude Code wants to add an automation: Fix failing checks");

    const box = screen.getByTestId("automation-asked");
    const more = () => screen.queryByText("Scroll to read all of it");
    expect(more()).toBeNull();
    await fireEvent(box, "layout", { nativeEvent: { layout: { height: 300 } } });
    await fireEvent(box, "contentSizeChange", 340, 900);
    expect(more()).toBeOnTheScreen();
    await fireEvent.scroll(box, { nativeEvent: { contentOffset: { y: 600 } } });
    expect(more()).toBeNull();
  });

  it("allows only the automation it shows, after a hold, and declines it on a tap", async () => {
    const link = heldLink({ session: session({ permission: automation() }) });
    await show(link);
    await fireEvent(screen.getByRole("button", { name: "Hold to allow, or press twice" }), "pressIn");
    await act(async () => void jest.advanceTimersByTime(1000));
    expect(answers(link)).toEqual([{ type: "permission", session: "a", option: "_arakun/automation-allow", call: "arakun-automation-1" }]);
    expect(asked()).toBeNull();
    await act(async () => link.set({ session: session({ permission: automation("arakun-automation-2") }) }));
    await press("Don't allow");
    expect(answers(link)[1]).toEqual({ type: "permission", session: "a", option: "_arakun/automation-decline", call: "arakun-automation-2" });
    expect(lastToast()).toBe("Don't allow");
  });

  it("keeps the card while the computer is away, and says why", async () => {
    const link = heldLink({ connected: false, session: session({ permission: permission() }) });
    await show(link);
    await press("Deny");
    expect(answers(link)).toEqual([]);
    expect(lastToast()).toBe("Not connected. Try again once it reconnects.");
    expect(asked()).not.toBeNull();
  });

  it("hides the card when the computer clears it, and shows the next one", async () => {
    const link = heldLink({ session: session({ permission: permission() }) });
    await show(link);
    expect(asked()).not.toBeNull();
    await act(async () => link.set({ session: { ...link.getState().session!, permission: null } }));
    expect(asked()).toBeNull();
    await act(async () => link.set({ session: { ...link.getState().session!, permission: permission("t2") } }));
    expect(asked()).not.toBeNull();
  });

  it("stays hidden once answered, before the computer clears it", async () => {
    const link = heldLink({ session: session({ permission: permission() }) });
    await show(link);
    await press("Deny");
    // A state message that still has it comes in.
    await act(async () => link.set({ session: { ...link.getState().session!, title: "Fixing the build" } }));
    expect(asked()).toBeNull();
  });

  it("announces a card that comes, once", async () => {
    // React Native's jest setup mocks it already, with the calls of the tests before.
    const say = jest.spyOn(AccessibilityInfo, "announceForAccessibility").mockClear();
    const link = heldLink({ session: session({ status: "working" }) });
    await show(link);
    await act(async () => link.set({ session: { ...link.getState().session!, permission: permission() } }));
    await act(async () => link.set({ session: { ...link.getState().session!, title: "Fixing the build" } }));
    expect(say.mock.calls.filter(([w]) => w === "Asks permission: ls")).toHaveLength(1);
  });

  it("answers a question", async () => {
    const question = { tool_call_id: "q1", questions: [{ question: "Which database?", options: ["Postgres", "SQLite"] }] };
    const link = heldLink({ session: session({ question }) });
    await show(link);
    await fireEvent.press(screen.getByRole("radio", { name: "SQLite" }));
    await press("Answer");
    expect(link.sent).toContainEqual({ type: "answer", session: "a", answers: ["SQLite"] });
    expect(screen.queryByText("Which database?")).toBeNull();
  });

  it("skips a question on a second tap", async () => {
    const question = { tool_call_id: "q1", questions: [{ question: "Which database?", options: ["Postgres"] }] };
    const link = heldLink({ session: session({ question }) });
    await show(link);
    await press("Skip");
    await press("Skip all?");
    expect(answers(link)).toEqual([{ type: "skip_question", session: "a" }]);
  });

  const secret = (priv: boolean) => ({ id: 7, label: "npm token", reason: "To publish.", fields: [{ name: "token", label: "Token" }], private: priv });

  it("sends a secret to the computer and hides the card", async () => {
    const link = heldLink({ session: session({ secret: secret(true) }) });
    await show(link);
    await fireEvent.changeText(screen.getByLabelText("Token"), "s3cret");
    await press("Save");
    expect(answers(link)).toEqual([{ type: "secret", session: "a", id: 7, values: ["s3cret"] }]);
    expect(screen.queryByText("npm token")).toBeNull();
  });

  it("declines a secret it cannot send safely", async () => {
    const link = heldLink({ session: session({ secret: secret(false) }) });
    await show(link);
    await press("Decline");
    expect(answers(link)).toEqual([{ type: "secret", session: "a", id: 7 }]);
  });
});
