// The scenarios of phone/src/routes/settings.test.tsx that the native app
// has, and the account's signed-in devices. Unpairing is the page's on the
// computer's own server; on the native app the account signs in instead.
import { act, fireEvent, render, screen } from "@testing-library/react-native";
import { Alert } from "react-native";

import { LinkContext } from "../lib/link";
import type { Me } from "../lib/model";
import { lastToast } from "../ui";
import { heldLink, type HeldLink } from "./demo";
import { deviceLine, kindName, Settings } from "./Settings";
import { testAccount, type Answers } from "./test-account";

jest.mock("expo-router", () => ({ useRouter: () => ({ canGoBack: () => true, back: jest.fn(), replace: jest.fn() }) }));

let mockAllowed: boolean | null = null;
let mockWant = true;
const mockSetWant = jest.fn();
jest.mock("../live/start", () => ({ liveAllowed: () => mockAllowed, useLiveWanted: () => mockWant, setLiveWanted: (on: boolean) => mockSetWant(on) }));

const now = Math.floor(Date.now() / 1000);
const devices = JSON.stringify([
  { id: "a".repeat(32), name: "Rik's iPhone", kind: "ios", last_used_at: now, current: true },
  { id: "b".repeat(32), name: "Studio", kind: "app", last_used_at: now - 7200 },
]);
const base: Answers = {
  "/me": [200, JSON.stringify({ github_id: 1, login: "octo", flags: [], plan: "free", notices: [] })],
  "/machines": [200, JSON.stringify([{ label: "aaaaaaaaaaaaaaaa", name: "Studio" }])],
  "GET /sessions": [200, devices],
};

/** Lets the account's answers come in. */
async function settle() {
  for (let i = 0; i < 10; i++) await act(async () => {});
}

async function show(me: Partial<Me> | null, answers: Answers = {}, link: HeldLink = heldLink({ host: "Studio", me: me as Me })) {
  const account = testAccount({ ...base, ...answers });
  await render(
    <account.Provider>
      <LinkContext.Provider value={link}>
        <Settings />
      </LinkContext.Provider>
    </account.Provider>,
  );
  await settle();
  return { ...account, link };
}

/** The choices picked, as their rows name them. */
const picked = () => screen.getAllByRole("button", { selected: true }).map((b) => b.props.accessibilityLabel);

describe("settings", () => {
  it("calls this end this phone, with who is signed in and what signing out does", async () => {
    await show(null);
    expect(screen.getByRole("header", { name: "This phone" })).toBeTruthy();
    expect(screen.getByText("Signed in as octo")).toBeTruthy();
    expect(screen.getByRole("button", { name: /^Sign out, This phone will need to sign in again/ })).toBeTruthy();
  });

  it("shows the defaults when the computer sent no numbers", async () => {
    await show({ notices: { done: true, input: true, error: true } });
    expect(screen.getByText("Only when I'm away for")).toBeTruthy();
    expect(screen.getByText("Turns shorter than this stay quiet")).toBeTruthy();
    expect(picked()).toEqual(["2 min", "30 s"]);
    expect(screen.getByRole("switch", { name: /^Turn finished/ })).toBeChecked();
  });

  it("shows what the computer chose, and posts the number picked with the three switches", async () => {
    const link = heldLink({ host: "Studio", me: { notices: { done: false, input: true, error: true, away_after_secs: 0, min_turn_secs: 60 } } });
    const sent = jest.fn(async () => new Response(JSON.stringify({ notifying: true, notices: { done: false, input: true, error: true, away_after_secs: 300, min_turn_secs: 60 } })));
    link.fetch = sent;
    await show(null, {}, link);
    expect(picked()).toEqual(["Always", "1 min"]);
    expect(screen.getByRole("switch", { name: /^Turn finished/ })).not.toBeChecked();
    // The away time's 5 min comes first; the shortest turn has one too.
    await fireEvent.press(screen.getAllByRole("button", { name: "5 min" })[0]);
    await settle();
    const [path, init] = sent.mock.calls[0] as unknown as [string, RequestInit];
    expect(path).toBe("/push");
    expect(JSON.parse(String(init.body))).toEqual({ notices: { done: false, input: true, error: true, away_after_secs: 300 } });
    expect(picked()).toEqual(["5 min", "1 min"]);
  });

  it("posts a switch with the other two, and puts it back when the computer does not take it", async () => {
    const link = heldLink({ host: "Studio", me: { notices: { done: true, input: true, error: true } } });
    const sent = jest.fn(async () => new Response("", { status: 500 }));
    link.fetch = sent;
    await show(null, {}, link);
    await fireEvent.press(screen.getByRole("switch", { name: /^Something went wrong/ }));
    await settle();
    const [, init] = sent.mock.calls[0] as unknown as [string, RequestInit];
    expect(JSON.parse(String(init.body))).toEqual({ notices: { done: true, input: true, error: false } });
    expect(screen.getByRole("switch", { name: /^Something went wrong/ })).toBeChecked();
    expect(lastToast()).toBe("Could not save that");
  });

  it("says notices come from one computer when the account has more", async () => {
    const two = JSON.stringify([
      { label: "aaaaaaaaaaaaaaaa", name: "Studio" },
      { label: "bbbbbbbbbbbbbbbb", name: "Laptop" },
    ]);
    await show({ notices: { done: true, input: true, error: true } }, { "/machines": [200, two] });
    expect(screen.getByText("Notifications come only from the computer opened last, Studio.")).toBeTruthy();
  });
});

describe("the Live Activity's switch", () => {
  const notices = { done: true, input: true, error: true };
  beforeEach(() => {
    mockAllowed = true;
    mockWant = true;
    mockSetWant.mockClear();
  });
  afterEach(() => {
    mockAllowed = null;
  });

  it("is on, and turns off", async () => {
    await show({ notices, live: false });
    const toggle = screen.getByRole("switch", { name: /^Live Activity/ });
    expect(toggle).toBeChecked();
    await fireEvent.press(toggle);
    expect(mockSetWant).toHaveBeenCalledWith(false);
  });

  it("shows as off while the system has them off, and offers its settings", async () => {
    mockAllowed = false;
    const alert = jest.spyOn(Alert, "alert").mockImplementation(() => {});
    await show({ notices, live: false });
    const toggle = screen.getByRole("switch", { name: /^Live Activity, Off in this phone's settings/ });
    expect(toggle).not.toBeChecked();
    await fireEvent.press(toggle);
    expect(alert).toHaveBeenCalledWith("Live Activities are off for Arakun", expect.any(String), expect.any(Array));
    alert.mockRestore();
  });

  it("is not there on a phone that has none, or with a computer that can't update one", async () => {
    const { unmount } = await show({ notices }).then(() => screen);
    expect(screen.queryByRole("switch", { name: /^Live Activity/ })).toBeNull();
    await unmount();
    mockAllowed = null;
    await show({ notices, live: false });
    expect(screen.queryByRole("switch", { name: /^Live Activity/ })).toBeNull();
  });
});

describe("the signed-in devices", () => {
  it("lists each with what it is and when it was used, this phone marked", async () => {
    await show(null);
    expect(screen.getByText("Rik's iPhone")).toBeTruthy();
    expect(screen.getByText("iPhone app · used now")).toBeTruthy();
    expect(screen.getByText("Arakun app · used 2h ago")).toBeTruthy();
    // The badge, beside the group of that name.
    expect(screen.getAllByText("This phone")).toHaveLength(2);
    // This phone signs out below, not from the list.
    expect(screen.queryByRole("button", { name: "Sign out Rik's iPhone" })).toBeNull();
  });

  it("signs another one out after asking, and reads the list again", async () => {
    const alert = jest.spyOn(Alert, "alert");
    const { asked } = await show(null, { [`DELETE /sessions/${"b".repeat(32)}`]: [204, ""] });
    await fireEvent.press(screen.getByRole("button", { name: "Sign out Studio" }));
    expect(alert).toHaveBeenCalledWith("Sign out Studio?", "It needs to sign in again to reach your computers.", expect.any(Array));
    const buttons = alert.mock.calls[0][2] as { text: string; onPress?: () => Promise<void> }[];
    await act(async () => buttons.find((b) => b.text === "Sign out")!.onPress!());
    await settle();
    expect(asked.some((r) => r.method === "DELETE" && r.url.endsWith(`/sessions/${"b".repeat(32)}`))).toBe(true);
    expect(asked.filter((r) => r.method === "GET" && r.url.endsWith("/sessions"))).toHaveLength(2);
    alert.mockRestore();
  });

  it("says when the account did not answer", async () => {
    await show(null, { "GET /sessions": [503, ""] });
    expect(screen.getByText("Could not ask your account.")).toBeTruthy();
  });

  it("names each kind of device", () => {
    expect(["app", "server", "phone", "ios", "android", "toaster", undefined].map(kindName)).toEqual([
      "Arakun app",
      "Server",
      "Phone page",
      "iPhone app",
      "Android app",
      "Device",
      "Device",
    ]);
    expect(deviceLine({ id: "x", name: "x", kind: "app" })).toBe("Arakun app");
  });
});
