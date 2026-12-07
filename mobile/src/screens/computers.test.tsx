// The account's computers on the native app: the list and each of its states,
// picking one, and signing out. The cases of phone/src/routes/computers.test.tsx
// that a native screen has; removing a computer and the cloud environments come
// with the account sheet (ARAKUN-1042, part 3).
import { act, fireEvent, renderRouter, screen } from "expo-router/testing-library";
import { Alert, Text } from "react-native";

import { AccountProvider } from "../account/AccountProvider";
import { AccountClient, type Request } from "../account/client";
import { ACCOUNT_HOST } from "../account/host";
import { AccountSession, type SessionStore } from "../account/session";
import { Computers, pickedComputer, seen } from "./Computers";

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
  { label: "aaaaaaaaaaaaaaaa", name: "Studio", kind: "app", online: true, last_seen_at: now },
  { label: "bbbbbbbbbbbbbbbb", name: "Build box", kind: "server", online: false, last_seen_at: now - 7200 },
]);

describe("when a computer was there", () => {
  it("says online, when it was last seen, or offline", () => {
    expect(seen({ label: "a", name: "a", online: true }, now)).toBe("Online");
    expect(seen({ label: "a", name: "a", online: false, last_seen_at: now - 300 }, now)).toBe("Last seen 5m ago");
    expect(seen({ label: "a", name: "a", online: false, last_seen_at: now - 10 }, now)).toBe("Last seen now");
    expect(seen({ label: "a", name: "a", online: false }, now)).toBe("Offline");
  });
});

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
    expect(pickedComputer()).toBe("bbbbbbbbbbbbbbbb");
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
