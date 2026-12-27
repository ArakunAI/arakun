/**
 * @jest-environment ./src/lib/page-environment.js
 */
import * as Haptics from "expo-haptics";
import { router, Stack } from "expo-router";
import { act, fireEvent, renderRouter, screen } from "expo-router/testing-library";
import { Text } from "react-native";

import { LinkContext } from "../../lib/link";
import type { LinkState, Session } from "../../lib/model";
import { lastToast, LOADING_DELAY_MS } from "../../ui";
import { resetListPrefs, setPinned } from "../../lib/listPrefs";
import { heldLink, type HeldLink } from "../demo";
import { GONE_AFTER_MS, SessionScreen } from "./SessionScreen";
import { STOP_WINDOW } from "./StopRow";

const mockPicked = jest.fn();
jest.mock("./pickShots", () => ({ ...jest.requireActual("./pickShots"), pickShots: (room: number) => mockPicked(room) }));
let mockFine = false;
jest.mock("../../ui/pointer", () => ({ useFinePointer: () => mockFine }));

// The scenarios of phone/src/routes/session.test.tsx and
// phone/src/components/session/Composer.test.tsx. The permission card, the
// changes and diff sheets and photos come with their own parts of the screen;
// the widths, the sheets' history steps and StrictMode's double mount are the
// page's.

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
  resetListPrefs();
  localStorage.clear();
  // As relay.js keeps a key as it is on the computer's own server.
  g.RELAY = { scoped: (key: string) => key };
});
afterEach(() => {
  mockFine = false;
  jest.useRealTimers();
  delete g.RELAY;
});

/** The list at `/` and the session screen at `/s/<id>`, over `link`. */
function show(link: HeldLink, url = "/s/a") {
  return renderRouter(
    {
      _layout: () => (
        <LinkContext.Provider value={link}>
          <Stack screenOptions={{ headerShown: false }} />
        </LinkContext.Provider>
      ),
      index: () => <Text>the list</Text>,
      "s/[session]": SessionScreen,
    },
    { initialUrl: url },
  );
}

// renderRouter runs on fake timers.
const tick = () => act(async () => jest.advanceTimersByTime(1));
const typeOf = (m: unknown) => (m as { type: string }).type;
const opens = (link: HeldLink) => link.sent.filter((m) => typeOf(m) === "open");
const sends = (link: HeldLink) => link.sent.filter((m) => typeOf(m) === "send");
const lastSend = (link: HeldLink) => sends(link).at(-1) as { text: string; sent: string };
const box = () => screen.getByLabelText(/^(Message|Queue a follow-up)/);
const write = (text: string) => fireEvent.changeText(box(), text);
const press = (name: string | RegExp) => fireEvent.press(screen.getByRole("button", { name }));

describe("the session screen", () => {
  it("shows nothing for the first 400 ms, then a loader until the session comes", async () => {
    jest.useFakeTimers();
    const link = heldLink();
    await show(link);
    await act(async () => jest.advanceTimersByTime(LOADING_DELAY_MS - 50));
    expect(screen.queryByText("Reading the session")).toBeNull();
    await act(async () => jest.advanceTimersByTime(50));
    expect(screen.getByText("Reading the session")).toBeTruthy();
    await act(async () => link.set({ session: session() }));
    expect(screen.queryByText("Reading the session")).toBeNull();
    expect(screen.getByRole("header", { name: "Fix the build" })).toBeTruthy();
  });

  it("shows the state, and the offline banner while the computer is away", async () => {
    const link = heldLink({ session: session(), host: "mbp" });
    await show(link);
    expect(screen.getByLabelText("Done")).toBeTruthy();
    await act(async () => link.set({ session: session({ status: "needs_input" }), inbox: [{ id: "a", status: "needs_input" }] }));
    expect(screen.getByLabelText("Needs you")).toBeTruthy();
    await act(async () => link.set({ connected: false }));
    expect(screen.getByText(/^Offline since /)).toBeTruthy();
    expect(screen.getByText("What you write waits here and goes out when it is back.")).toBeTruthy();
    await act(async () => link.set({ connected: true }));
    expect(screen.queryByText(/^Offline since /)).toBeNull();
  });

  it("says the session is gone when the computer does not know it, with a way back", async () => {
    const link = heldLink();
    const app = await show(link);
    await act(async () => link.set({ session: { ...session({ loaded: false }), gone: true } }));
    expect(screen.getByText("This session is gone")).toBeTruthy();
    await press("Back to sessions");
    expect(app.getPathname()).toBe("/");
  });

  it("takes the session as gone when a connected computer does not send it in time", async () => {
    jest.useFakeTimers();
    const link = heldLink({ connected: false });
    await show(link);
    // Offline it waits as long as it takes.
    await act(async () => jest.advanceTimersByTime(GONE_AFTER_MS * 2));
    expect(screen.queryByText("This session is gone")).toBeNull();
    await act(async () => link.set({ connected: true }));
    await act(async () => jest.advanceTimersByTime(GONE_AFTER_MS - 1000));
    expect(screen.queryByText("This session is gone")).toBeNull();
    await act(async () => jest.advanceTimersByTime(1000));
    expect(screen.getByText("This session is gone")).toBeTruthy();
    // A reconnect asks again: a fresh wait, not the old verdict.
    await act(async () => link.set({ connected: false }));
    await act(async () => link.set({ connected: true }));
    expect(screen.queryByText("This session is gone")).toBeNull();
    await act(async () => jest.advanceTimersByTime(GONE_AFTER_MS));
    expect(screen.getByText("This session is gone")).toBeTruthy();
  });

  it("opens the session when the app lands on its address, once", async () => {
    const link = heldLink();
    await show(link);
    await tick();
    expect(opens(link)).toEqual([{ type: "open", session: "a" }]);
    expect(link.sent).not.toContainEqual({ type: "close" });
  });

  it("does not open again what the row tap opened", async () => {
    const link = heldLink({ session: session() });
    await show(link);
    await tick();
    expect(opens(link)).toEqual([]);
  });

  it("goes straight to a session that needs you, or a pinned one, when Back is held", async () => {
    const inbox = [
      { id: "a", title: "This one", status: "working" },
      { id: "n", title: "Waits", status: "needs_input", project: "web" },
      { id: "p", title: "Kept", status: "idle" },
      { id: "x", title: "Other", status: "idle" },
    ] as LinkState["inbox"];
    setPinned("mbp", "p", true);
    const link = heldLink({ session: session(), inbox, host: "mbp" });
    const app = await show(link);
    const back = screen.getByRole("button", { name: "Back" });
    expect(back.props.accessibilityActions).toEqual([{ name: "longpress", label: "Go to another session" }]);
    await fireEvent(back, "longPress");
    expect(screen.getByRole("button", { name: "Kept, Pinned" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Other/ })).toBeNull();
    await press("Waits, Needs you · web");
    await tick();
    expect(app.getPathname()).toBe("/s/n");
    expect(opens(link).at(-1)).toEqual({ type: "open", session: "n" });
  });

  it("lists a captain's workers, the ones that need you first, and opens one", async () => {
    const inbox = [
      { id: "a", title: "Rate limit", status: "working", captain: true },
      { id: "w1", title: "Limiter tests", status: "idle", opener: "a", agent: "claude", project: "web", env: "env/otter", updated: 0 },
      { id: "w2", title: "Client id", status: "needs_input", opener: "a", asks: { kind: "permission", text: "npm test" } },
      { id: "w3", title: "Docs", status: "working", opener: "w1", agent: "codex", project: "web" },
      { id: "x", title: "Other", status: "working" },
    ] as LinkState["inbox"];
    const link = heldLink({ session: session(), inbox, host: "mbp" });
    const app = await show(link);
    expect(screen.queryByRole("button", { name: /^Worker of/ })).toBeNull();
    await press("3 workers · 1 needs you · 1 working. Show them");
    const cards = screen.getAllByRole("button", { name: /Open its session$/ }).map((c) => c.props.accessibilityLabel);
    expect(cards).toEqual([
      "Client id, Needs you, Run: npm test. Open its session",
      "Docs, Working, Codex. Open its session",
      "Limiter tests, Done, Claude Code · env/otter. Open its session",
    ]);
    await press(/^Docs, Working/);
    await tick();
    expect(app.getPathname()).toBe("/s/w3");
    expect(opens(link).at(-1)).toEqual({ type: "open", session: "w3" });
  });

  it("names a worker's captain, and goes to it", async () => {
    const inbox = [
      { id: "c", title: "Rate limit", status: "working" },
      { id: "w", title: "Docs", status: "working", opener: "c" },
      { id: "a", title: "Fix the build", status: "idle", opener: "w" },
    ] as LinkState["inbox"];
    const link = heldLink({ session: session(), inbox, host: "mbp" });
    const app = await show(link);
    // The captain is the first of the line, not the worker that started this one.
    expect(screen.queryByRole("button", { name: /Show them$/ })).toBeNull();
    await press("Worker of Rate limit. Open its captain");
    await tick();
    expect(app.getPathname()).toBe("/s/c");
    expect(opens(link).at(-1)).toEqual({ type: "open", session: "c" });
  });

  it("closes the session on the way out", async () => {
    const link = heldLink({ session: session() });
    const app = await show(link);
    await press("Back");
    await tick();
    expect(app.getPathname()).toBe("/");
    expect(link.sent).toContainEqual({ type: "close" });
    expect(link.getState().session).toBeNull();
  });

  it("shows the title and the agent's lines, and asks for older ones", async () => {
    const link = heldLink({
      session: session({ from: 40, count: 42, entries: [{ type: "user", text: "hello" }, { type: "agent", text: "**hi** there" }] }),
    });
    await show(link);
    expect(screen.getByRole("header", { name: "Fix the build" })).toBeTruthy();
    expect(screen.getByText("hello")).toBeTruthy();
    // Who is talking, over what comes first after your words.
    expect(screen.getByText("Claude Code")).toBeTruthy();
    expect(screen.getByText("hi")).toBeTruthy();
    await press("Load 40 earlier");
    expect(link.sent).toContainEqual({ type: "entries", session: "a", from: 0, to: 40 });
    expect(screen.getByText("Loading…")).toBeTruthy();
    const older = Array.from({ length: 40 }, (_, i) => ({ type: "notice", text: `n${i}` }));
    const s = link.getState().session!;
    await act(async () => link.set({ session: { ...s, from: 0, entries: [...older, ...s.entries] } }));
    expect(screen.queryByText("Loading…")).toBeNull();
    expect(screen.queryByRole("button", { name: /earlier/ })).toBeNull();
    expect(screen.getByText("hi")).toBeTruthy();
  });

  it("asks for older entries when the list reaches the top", async () => {
    const link = heldLink({ session: session({ from: 150, count: 151, entries: [{ type: "notice", text: "a" }] }) });
    await show(link);
    await fireEvent(screen.getByTestId("transcript"), "endReached");
    expect(link.sent).toContainEqual({ type: "entries", session: "a", from: 50, to: 150 });
  });

  it("mutes the session from its header, and offers to unmute it", async () => {
    const link = heldLink({ session: session(), me: { muted: [] } });
    const fetch = jest.fn().mockResolvedValue({ ok: true, json: async () => ({ muted: ["a"] }) });
    link.fetch = fetch;
    await show(link);
    await press("Mute");
    await tick();
    const [path, init] = fetch.mock.calls[0];
    expect(path).toBe("/mute");
    expect(JSON.parse(init.body)).toEqual({ session: "a", muted: true });
    expect(screen.getByRole("button", { name: "Unmute" })).toBeTruthy();
  });

  it("offers no mute for a computer that does not know muting", async () => {
    await show(heldLink({ session: session(), me: {} }));
    expect(screen.queryByRole("button", { name: "Mute" })).toBeNull();
  });

  it("keeps it unmuted when the computer cannot be reached", async () => {
    const link = heldLink({ session: session(), me: { muted: [] } });
    await show(link);
    await press("Mute");
    await tick();
    expect(screen.getByRole("button", { name: "Mute" })).toBeTruthy();
  });
});

describe("waiting messages", () => {
  // Sent while the computer was away: the app promised to keep it.
  const waitOffline = async (link: HeldLink) => {
    const app = await show(link);
    await write("later");
    await press("Send");
    expect(screen.getByText("Waiting to send · sends when reconnected")).toBeTruthy();
    return app;
  };

  it("keeps a waiting message when the session is left and opened again, and sends it once linked", async () => {
    const link = heldLink({ connected: false, session: session() });
    await waitOffline(link);
    await press("Back");
    await tick();
    await act(async () => link.set({ session: session() }));
    await act(async () => router.push("/s/a"));
    await tick();
    expect(screen.getByText("later")).toBeTruthy();
    expect(screen.getByText("Waiting to send · sends when reconnected")).toBeTruthy();
    expect(sends(link)).toEqual([]);
    await act(async () => {
      link.set({ connected: true });
      link.emit({ type: "linked" });
    });
    expect(sends(link)).toEqual([{ type: "send", session: "a", text: "later", sent: expect.any(String) }]);
    expect(screen.getByText("Sending…")).toBeTruthy();
  });

  it("sends a message that waited across a restart once the computer is back", async () => {
    const first = await waitOffline(heldLink({ connected: false, session: session() }));
    await first.unmount();
    // Opened again with the computer back: the linked event came before the screen.
    const link = heldLink({ session: session() });
    await show(link);
    await tick();
    expect(sends(link)).toEqual([{ type: "send", session: "a", text: "later", sent: expect.any(String) }]);
    expect(screen.getByText("Sending…")).toBeTruthy();
  });

  it("asks a sleeping environment to wake, and offers the message back when it will not", async () => {
    const link = heldLink({ connected: false, pcOffline: 5, session: session() });
    link.wake = jest.fn();
    await waitOffline(link);
    expect(link.wake).toHaveBeenCalledTimes(1);
    await act(async () => {
      link.set({ wakeRefused: "This month's hours are used." });
      link.emit({ type: "wake-refused", message: "This month's hours are used." });
    });
    expect(screen.getAllByText("This month's hours are used.").length).toBeGreaterThan(0);
    await press("Take back: later");
    expect(screen.getByDisplayValue("later")).toBeTruthy();
    // Nothing is left to go out when it is back.
    await act(async () => {
      link.set({ connected: true });
      link.emit({ type: "linked" });
    });
    expect(sends(link)).toEqual([]);
  });

  it("keeps waiting messages apart per session", async () => {
    await (await waitOffline(heldLink({ connected: false, session: session() }))).unmount();
    await show(heldLink({ connected: false, session: session({ id: "b" }) }), "/s/b");
    expect(screen.queryByText("later")).toBeNull();
  });
});

describe("the composer", () => {
  it("names the agent, and says a message waits while the agent works", async () => {
    const link = heldLink({ session: session() });
    await show(link);
    expect(screen.getByLabelText("Message Claude Code")).toBeTruthy();
    await act(async () => link.set({ session: session({ status: "working" }) }));
    expect(screen.getByLabelText("Queue a follow-up")).toBeTruthy();
  });

  it("keeps the draft per session, across a remount", async () => {
    const first = await show(heldLink({ session: session() }));
    await write("half a thought");
    expect(localStorage.getItem("arakun.draft:a")).toBe("half a thought");
    await first.unmount();
    await show(heldLink({ session: session() }));
    expect(box().props.value).toBe("half a thought");
  });

  it("stops only on a second tap within the window", async () => {
    const link = heldLink({ session: session({ status: "working" }) });
    await show(link);
    jest.useFakeTimers();
    await press("Stop");
    expect(link.sent).not.toContainEqual(expect.objectContaining({ type: "cancel" }));
    await act(async () => jest.advanceTimersByTime(STOP_WINDOW + 1));
    // The window went by: this tap only arms it again.
    await press("Stop");
    expect(link.sent).not.toContainEqual(expect.objectContaining({ type: "cancel" }));
    await act(async () => jest.advanceTimersByTime(STOP_WINDOW - 1));
    await press("Press again to stop");
    expect(link.sent).toContainEqual({ type: "cancel", session: "a", keep_queue: true });
  });

  it("shows a sent message as pending until the computer has it", async () => {
    const link = heldLink({ session: session() });
    await show(link);
    await write("run the tests");
    await press("Send");
    expect(link.sent).toContainEqual({ type: "send", session: "a", text: "run the tests", sent: expect.any(String) });
    expect(screen.getByText("Sending…")).toBeTruthy();
    expect(box().props.value).toBe("");
    // An agent line alone does not settle it.
    await act(async () => link.set({ session: session({ count: 1, entries: [{ type: "agent", text: "ok" }] }) }));
    expect(screen.getByText("Sending…")).toBeTruthy();
    await act(async () => link.set({ session: session({ count: 2, entries: [{ type: "agent", text: "ok" }, { type: "user", text: "run the tests" }] }) }));
    expect(screen.queryByText("Sending…")).toBeNull();
  });

  it("gives a light tap when a message goes, and the error's when an act needs the computer and it is away", async () => {
    jest.mocked(Haptics.impactAsync).mockClear();
    jest.mocked(Haptics.notificationAsync).mockClear();
    const link = heldLink({ session: session({ status: "working" }) });
    await show(link);
    await write("one more thing");
    await press("Send");
    expect(Haptics.impactAsync).toHaveBeenCalledWith(Haptics.ImpactFeedbackStyle.Light);
    expect(Haptics.notificationAsync).not.toHaveBeenCalled();
    // Stopping needs the link now: away, the phone says so in the hand and in words.
    await act(async () => link.set({ connected: false }));
    await press("Stop");
    await press("Press again to stop");
    expect(Haptics.notificationAsync).toHaveBeenCalledWith(Haptics.NotificationFeedbackType.Error);
    expect(lastToast()).toBe("Not connected. Try again once it reconnects.");
  });

  it("turns Send off with nothing written", async () => {
    await show(heldLink({ session: session() }));
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    await write("  ");
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
  });

  it("marks a message the server never got, and sends it again on Retry", async () => {
    const link = heldLink({ session: session() });
    await show(link);
    await write("deploy it");
    await press("Send");
    const first = lastSend(link);
    // Another id is not this message.
    await act(async () => link.emit({ type: "unsent", session: "a", sent: "other", message: "Lost." }));
    expect(screen.getByText("Sending…")).toBeTruthy();
    await act(async () => link.emit({ type: "unsent", session: "a", sent: first.sent, message: "The server was not connected." }));
    expect(screen.queryByText("Sending…")).toBeNull();
    expect(screen.getByText("The server was not connected.")).toBeTruthy();
    // A user entry from elsewhere does not settle it: its copy is not coming.
    await act(async () => link.set({ session: session({ count: 1, entries: [{ type: "user", text: "from the desktop" }] }) }));
    expect(screen.getByText("The server was not connected.")).toBeTruthy();
    await press("Retry: deploy it");
    const again = lastSend(link);
    expect(again.text).toBe("deploy it");
    expect(again.sent).not.toBe(first.sent);
    expect(screen.queryByText("The server was not connected.")).toBeNull();
    expect(screen.getByText("Sending…")).toBeTruthy();
  });

  it("takes a message the server never got back into the box", async () => {
    const link = heldLink({ session: session() });
    await show(link);
    await write("deploy it");
    await press("Send");
    await act(async () => link.emit({ type: "unsent", session: "a", sent: lastSend(link).sent, message: "Not sent." }));
    await write("first");
    const before = link.sent.length;
    await press("Take back: deploy it");
    expect(box().props.value).toBe("first\n\ndeploy it");
    expect(screen.queryByText("Not sent.")).toBeNull();
    expect(link.sent.length).toBe(before);
  });
});

describe("completions", () => {
  it("lists the session's commands for / and puts the pick in the box", async () => {
    const link = heldLink({ session: session(), commands: [{ name: "review", description: "Review a pull request" }, { name: "compact" }] });
    await show(link);
    await write("/re");
    expect(screen.getByLabelText("Commands")).toBeTruthy();
    expect(screen.queryByText("/compact")).toBeNull();
    await fireEvent.press(screen.getByRole("menuitem", { name: /\/review/ }));
    expect(box().props.value).toBe("/review ");
    expect(screen.queryByLabelText("Commands")).toBeNull();
  });

  it("asks for the files on the first @ and lists them once they come", async () => {
    const link = heldLink({ session: session(), inbox: [{ id: "a", place: "/w/app" }] });
    await show(link);
    await write("look at @ma");
    expect(link.sent).toContainEqual({ type: "list_files", place: "/w/app" });
    await write("look at @mai");
    expect(link.sent.filter((m) => typeOf(m) === "list_files")).toHaveLength(1);
    await act(async () => link.set({ files: { place: "/w/app", files: ["src/main.rs", "README.md"], more: false } }));
    await fireEvent.press(screen.getByRole("menuitem", { name: "src/main.rs" }));
    expect(box().props.value).toBe("look at @src/main.rs ");
  });

  it("says when the computer sent only part of the files", async () => {
    const link = heldLink({ session: session(), inbox: [{ id: "a", place: "/w/app" }], files: { place: "/w/app", files: ["src/main.rs"], more: true } });
    await show(link);
    await write("@mai");
    expect(screen.getByText("Some files are not listed. Type more of the name.")).toBeTruthy();
    await write("@zzz");
    expect(screen.queryByRole("menuitem")).toBeNull();
    expect(screen.getByText("No match among the files listed. Type the path.")).toBeTruthy();
  });

  it("hides the list until the word changes", async () => {
    await show(heldLink({ session: session(), commands: [{ name: "review" }] }));
    await write("/re");
    await press("Hide commands");
    expect(screen.queryByLabelText("Commands")).toBeNull();
    await write("/rev");
    expect(screen.getByLabelText("Commands")).toBeTruthy();
  });
});

describe("the keys, with a mouse", () => {
  /** Whether the box was kept from the key: it did something else. */
  const key = async (name: string, over = {}) => {
    const preventDefault = jest.fn();
    await fireEvent(box(), "keyPress", { nativeEvent: { key: name, ...over }, preventDefault });
    return preventDefault.mock.calls.length > 0;
  };
  const commands = [{ name: "review" }, { name: "rename" }, { name: "compact" }];

  it("sends on Enter, and adds a line with Shift", async () => {
    mockFine = true;
    const link = heldLink({ session: session() });
    await show(link);
    await write("hello");
    expect(await key("Enter", { shiftKey: true })).toBe(false);
    expect(sends(link)).toHaveLength(0);
    expect(await key("Enter")).toBe(true);
    expect(lastSend(link)).toMatchObject({ text: "hello" });
    expect(box().props.value).toBe("");
    // Nothing written: no message, and no empty line.
    expect(await key("Enter")).toBe(true);
    expect(sends(link)).toHaveLength(1);
  });

  it("queues on Enter while the agent works, and stops the turn with Ctrl or ⌘", async () => {
    mockFine = true;
    const link = heldLink({ session: session({ status: "working" }) });
    await show(link);
    await write("later");
    await key("Enter");
    expect(lastSend(link)).not.toHaveProperty("now");
    await write("at once");
    await key("Enter", { metaKey: true });
    expect(lastSend(link)).toMatchObject({ text: "at once", now: true });
  });

  it("leaves Enter to the box where a finger types", async () => {
    const link = heldLink({ session: session() });
    await show(link);
    await write("hello");
    expect(await key("Enter")).toBe(false);
    expect(sends(link)).toHaveLength(0);
  });

  it("moves in the commands with the arrows, and picks with Enter or Tab", async () => {
    mockFine = true;
    const link = heldLink({ session: session(), commands });
    await show(link);
    await write("/re");
    await key("ArrowDown");
    expect(screen.getByRole("menuitem", { selected: true, name: "/rename" })).toBeTruthy();
    await key("Enter");
    expect(box().props.value).toBe("/rename ");
    expect(sends(link)).toHaveLength(0);
    await write("/re");
    await key("ArrowUp");
    await key("ArrowUp");
    await key("Tab");
    expect(box().props.value).toBe("/review ");
  });

  it("sends a command written in full, and hides the list on Escape", async () => {
    mockFine = true;
    const link = heldLink({ session: session(), commands });
    await show(link);
    await write("/re");
    await key("Escape");
    expect(screen.queryByLabelText("Commands")).toBeNull();
    await write("/compact");
    await key("Enter");
    expect(lastSend(link)).toMatchObject({ text: "/compact" });
  });
});

describe("the queue", () => {
  it("takes a queued prompt back into the box", async () => {
    const link = heldLink({ session: session({ status: "working", queue: ["first", "second"] }) });
    await show(link);
    await write("draft");
    await press("Take back: second");
    expect(link.sent).toContainEqual({ type: "unqueue", session: "a", index: 1, text: "second" });
    expect(box().props.value).toBe("draft\n\nsecond");
  });

  it("offers Resume only while the queue is paused", async () => {
    const link = heldLink({ session: session({ queue: ["next"] }) });
    await show(link);
    expect(screen.queryByRole("button", { name: "Resume" })).toBeNull();
    await act(async () => link.set({ session: session({ queue: ["next"], queue_paused: true }) }));
    await press("Resume");
    expect(link.sent).toContainEqual({ type: "resume_queue", session: "a" });
  });

  it("shows a sent prompt the computer queued once, in the queue", async () => {
    const link = heldLink({ session: session({ status: "working" }) });
    await show(link);
    await write("after this");
    await press("Send");
    expect(screen.getByText("Sending…")).toBeTruthy();
    await act(async () => link.set({ session: session({ status: "working", queue: ["after this"] }) }));
    expect(screen.queryByText("Sending…")).toBeNull();
    expect(screen.getByRole("button", { name: "Take back: after this" })).toBeTruthy();
  });

  it("stops and sends what is written", async () => {
    const link = heldLink({ session: session({ status: "working" }) });
    await show(link);
    await write("do this instead");
    await press("Stop and send");
    await press("Press again to stop and send");
    expect(link.sent).toContainEqual({ type: "send", session: "a", text: "do this instead", now: true, sent: expect.any(String) });
  });
});

describe("shortcuts", () => {
  it("keeps a held message as a shortcut that sends on a tap while the agent waits", async () => {
    const link = heldLink({ session: session({ count: 1, entries: [{ type: "user", text: "run the tests" }] }) });
    await show(link);
    await fireEvent(screen.getByText("run the tests"), "longPress");
    expect(screen.getByRole("header", { name: "New shortcut" })).toBeTruthy();
    await press("Save shortcut");
    expect(JSON.parse(localStorage.getItem("arakun.shortcuts")!)).toEqual([expect.objectContaining({ text: "run the tests", send: true })]);
    await press("run the tests");
    expect(lastSend(link).text).toBe("run the tests");
  });

  it("puts a shortcut with a blank in the box", async () => {
    localStorage.setItem("arakun.shortcuts", JSON.stringify([{ id: "1", text: "look at issue {number}" }]));
    await show(heldLink({ session: session() }));
    await fireEvent(box(), "focus");
    await press("look at issue …");
    expect(box().props.value).toBe("look at issue ");
  });
});

describe("photos", () => {
  const shot = (name: string) => ({ name, b64: "QUJD", thumb: `file:///${name}` });

  it("sends the photos picked in pieces, then the message that names them", async () => {
    mockPicked.mockResolvedValueOnce([shot("cat.jpg")]);
    const link = heldLink({ session: session() });
    await show(link);
    await press("Add photos");
    expect(mockPicked).toHaveBeenCalledWith(4);
    await press("Send");
    const upload = link.sent.find((m) => typeOf(m) === "upload") as { upload: string; name: string; data: string };
    expect(upload).toMatchObject({ session: "a", name: "cat.jpg", part: 0, of: 1, data: "QUJD" });
    expect(lastSend(link)).toMatchObject({ text: "(photo)", uploads: [upload.upload] });
    expect(screen.queryByRole("button", { name: "Remove cat.jpg" })).toBeNull();
  });

  it("takes a photo back out before sending", async () => {
    mockPicked.mockResolvedValueOnce([shot("a.jpg"), shot("b.jpg")]);
    const link = heldLink({ session: session() });
    await show(link);
    await press("Add photos");
    await press("Remove a.jpg");
    await write("look");
    await press("Send");
    expect(lastSend(link)).toMatchObject({ text: "look", uploads: [expect.any(String)] });
  });

  it("keeps the photos while the computer is away: they need the link", async () => {
    mockPicked.mockResolvedValueOnce([shot("cat.jpg")]);
    const link = heldLink({ connected: false, session: session() });
    await show(link);
    await press("Add photos");
    await press("Send");
    expect(sends(link)).toEqual([]);
    expect(screen.getByRole("button", { name: "Remove cat.jpg" })).toBeTruthy();
  });
});

