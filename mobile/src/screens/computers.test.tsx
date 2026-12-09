// The account's computers on the native app: the list and each of its states,
// picking one, and signing out. The cases of phone/src/routes/computers.test.tsx
// that a native screen has; the cloud environments are still to come.
import { act, fireEvent, renderRouter, screen } from "expo-router/testing-library";
import { Alert, Text } from "react-native";

import { AccountProvider } from "../account/AccountProvider";
import { AccountClient, type Request } from "../account/client";
import { ACCOUNT_HOST } from "../account/host";
import { AccountSession, type SessionStore } from "../account/session";
import { lastToast } from "../ui";
import { pick, pickedComputer } from "../account/picked";
import { Computers, seen } from "./Computers";

const now = 1_700_000_000;

function memoryStore(value: string | null): SessionStore & { value: string | null } {
  return {
    value,
    async load() {
      return this.value;
    },
    async save(v) {
      this.value = v;
      return true;
    },
  };
}

/** Lets the async work run until `look` finds what it looks for. */
async function until<T>(look: () => T): Promise<T> {
  for (let i = 0; ; i++) {
    await act(async () => {
      await Promise.resolve();
    });
    try {
      return look();
    } catch (e) {
      if (i >= 30) throw e;
    }
  }
}

/** The screen on a host whose `/machines` answers each of `answers` in turn. */
async function show(answers: [number, string][], extra: Record<string, [number, string]> = {}) {
  const asked: Request[] = [];
  const store = memoryStore("kept");
  const client = new AccountClient(ACCOUNT_HOST, async (r) => {
    asked.push(r);
    const path = new URL(r.url).pathname;
    const [status, text] = path === "/machines" ? (answers.length > 1 ? answers.shift()! : answers[0]) : (extra[path] ?? [404, ""]);
    return { status, text };
  });
  const open = () => AccountSession.open(client, store);
  const { Slot } = jest.requireActual("expo-router");
  await renderRouter(
    {
      _layout: () => (
        <AccountProvider open={open}>
          <Slot />
        </AccountProvider>
      ),
      computers: Computers,
      index: () => <Text>Home</Text>,
    },
    { initialUrl: "/computers" },
  );
  return { asked, store };
}

const list = JSON.stringify([
  { label: "aaaaaaaaaaaaaaaa", name: "Studio", pub: "AAAA", kind: "app", online: true, last_seen_at: now },
  { label: "bbbbbbbbbbbbbbbb", name: "Build box", pub: "BBBB", kind: "server", online: false, last_seen_at: now - 7200 },
]);

describe("when a computer was there", () => {
  it("says online, when it was last seen, or offline", () => {
    expect(seen({ online: true }, now)).toBe("Online");
    expect(seen({ online: false, last_seen_at: now - 300 }, now)).toBe("Last seen 5m ago");
    expect(seen({ online: false, last_seen_at: now - 10 }, now)).toBe("Last seen now");
    expect(seen({ online: false }, now)).toBe("Offline");
  });
});

beforeEach(() => pick(null));

describe("the computers", () => {
  it("lists each with what it is and whether it is there, asking with the session", async () => {
    const { asked } = await show([[200, list]]);
    await until(() => screen.getByRole("button", { name: /Studio/ }));
    expect(screen.getByText("Arakun app · Online")).toBeTruthy();
    expect(screen.getByText(/^Server · Last seen/)).toBeTruthy();
    expect(asked[0].headers.Authorization).toBe("Bearer kept");
  });

  it("opens the list of the one picked", async () => {
    await show([[200, list]]);
    await fireEvent.press(await until(() => screen.getByRole("button", { name: /Build box/ })));
    await until(() => screen.getByText("Home"));
    expect(pickedComputer()).toEqual({ label: "bbbbbbbbbbbbbbbb", name: "Build box", pub: "BBBB", kind: "server" });
  });

  it("says what to do when there are none", async () => {
    await show([[200, "[]"]]);
    expect(await until(() => screen.getByText("No computers yet"))).toBeTruthy();
    expect(screen.getByText("Sign in to Arakun on your computer. Signed in already? Turn on its Phone tab.")).toBeTruthy();
  });

  it("says when they did not load, and reads them again on Retry", async () => {
    await show([
      [503, ""],
      [200, list],
    ]);
    await until(() => screen.getByText("Your computers didn't load"));
    await fireEvent.press(screen.getByRole("button", { name: /Try again|Retry/ }));
    expect(await until(() => screen.getByRole("button", { name: /Studio/ }))).toBeTruthy();
  });

  it("gives the operator's reason when the account is blocked", async () => {
    await show([[403, JSON.stringify({ error: "blocked", reason: "Too many sign-ins." })]]);
    await until(() => screen.getByText("This account can't use the relay"));
    expect(screen.getByText("This GitHub account is blocked from the relay. Too many sign-ins.")).toBeTruthy();
  });

  it("forgets a session the account no longer takes", async () => {
    const { store } = await show([[401, ""]]);
    await until(() => expect(store.value).toBeNull());
  });
});

describe("removing a computer", () => {
  const label = "bbbbbbbbbbbbbbbb";
  /** Edit, Remove on Build box, then Remove in the question. */
  async function removeBuildBox(alert: jest.SpyInstance) {
    await fireEvent.press(await until(() => screen.getByRole("button", { name: "Edit computers" })));
    // Editing, a row no longer opens its computer.
    expect(screen.queryByRole("button", { name: /^Build box,/ })).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: "Remove Build box" }));
    expect(alert).toHaveBeenCalledWith("Remove Build box from your account?", "If it is still signed in, it comes back the next time it connects.", expect.any(Array));
    const buttons = alert.mock.calls[0][2] as { text: string; onPress?: () => Promise<void> }[];
    await act(async () => buttons.find((b) => b.text === "Remove")!.onPress!());
  }

  it("asks first, removes it from the account, reads the list again and forgets it if it was picked", async () => {
    const alert = jest.spyOn(Alert, "alert");
    pick({ label, name: "Build box", pub: "BBBB" });
    const { asked } = await show([[200, list]], { [`/machines/${label}`]: [204, ""] });
    await removeBuildBox(alert);
    await until(() => expect(asked.filter((r) => r.url.endsWith("/machines"))).toHaveLength(2));
    expect(asked.some((r) => r.method === "DELETE" && r.url.endsWith(`/machines/${label}`))).toBe(true);
    expect(pickedComputer()).toBeNull();
    alert.mockRestore();
  });

  it("says when it could not", async () => {
    const alert = jest.spyOn(Alert, "alert");
    await show([[200, list]], { [`/machines/${label}`]: [500, ""] });
    await removeBuildBox(alert);
    expect(lastToast()).toBe("Could not remove Build box");
    alert.mockRestore();
  });
});

describe("signing out", () => {
  it("asks first, then forgets the session here and ends it on the server", async () => {
    const alert = jest.spyOn(Alert, "alert");
    const { asked, store } = await show([[200, list]], { "/auth/logout": [204, ""] });
    await until(() => screen.getByRole("button", { name: /Studio/ }));
    await fireEvent.press(screen.getByRole("button", { name: "Sign out" }));
    expect(alert).toHaveBeenCalledWith("Sign out of this phone?", "You can sign in again at any time.", expect.any(Array));
    expect(store.value).toBe("kept");
    const buttons = alert.mock.calls[0][2] as { text: string; onPress?: () => void }[];
    await act(async () => buttons.find((b) => b.text === "Sign out")!.onPress!());
    await until(() => expect(store.value).toBeNull());
    await until(() => expect(asked.some((r) => r.url.endsWith("/auth/logout"))).toBe(true));
    alert.mockRestore();
  });
});
