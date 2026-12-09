// The account button over the list and the sheet it opens, as the phone
// page's AccountSheet has them.
import { act, fireEvent, renderRouter, screen } from "expo-router/testing-library";
import { Alert, Text } from "react-native";

import { LinkContext } from "../lib/link";
import { lastToast } from "../ui";
import { AccountButton } from "./AccountSheet";
import { pick, pickedComputer } from "../account/picked";
import { heldLink, type HeldLink } from "./demo";
import { testAccount, type Answers } from "./test-account";

const now = Math.floor(Date.now() / 1000);
const answers: Answers = {
  "/me": [200, JSON.stringify({ github_id: 1, login: "octo", flags: [], plan: "free", notices: [] })],
  "/machines": [
    200,
    JSON.stringify([
      { label: "aaaaaaaaaaaaaaaa", name: "Studio", pub: "AAAA", kind: "app", online: true },
      { label: "bbbbbbbbbbbbbbbb", name: "Build box", pub: "BBBB", kind: "server", online: false, last_seen_at: now - 7200 },
    ]),
  ],
  "/auth/logout": [204, ""],
};

async function settle() {
  for (let i = 0; i < 10; i++) await act(async () => {});
}

/** The button on a page at `/`, the pages it leads to naming themselves. */
async function show(kept: string | null = "kept", link: HeldLink = heldLink({ host: "Studio" })) {
  const account = testAccount(answers, kept);
  const { Slot } = jest.requireActual("expo-router");
  await renderRouter(
    {
      _layout: () => (
        <account.Provider>
          <LinkContext.Provider value={link}>
            <Slot />
          </LinkContext.Provider>
        </account.Provider>
      ),
      index: () => <AccountButton />,
      usage: () => <Text>Plan limits page</Text>,
      settings: () => <Text>Settings page</Text>,
      computers: () => <Text>Computers page</Text>,
    },
    { initialUrl: "/" },
  );
  await settle();
  return { ...account, link };
}

async function open() {
  await fireEvent.press(screen.getByRole("button", { name: "Account" }));
  await settle();
}

describe("the account button", () => {
  beforeEach(() => pick({ label: "aaaaaaaaaaaaaaaa", name: "Studio", pub: "AAAA" }));

  it("shows the account's initial and opens a sheet named by its login", async () => {
    await show();
    expect(screen.getByText("O")).toBeTruthy();
    await open();
    expect(screen.getByRole("header", { name: "octo" })).toBeTruthy();
  });

  it("lists the account's computers, the one in use checked, and opens another", async () => {
    await show();
    await open();
    expect(screen.getByRole("button", { name: "Studio, Online" })).toBeSelected();
    await fireEvent.press(screen.getByRole("button", { name: /^Build box, Last seen/ }));
    expect(pickedComputer()?.label).toBe("bbbbbbbbbbbbbbbb");
  });

  it.each([
    ["Plan limits, How much of each agent's plan is used", "Plan limits page"],
    ["Settings", "Settings page"],
    ["Manage computers", "Computers page"],
  ])("goes to %s", async (row, page) => {
    await show();
    await open();
    await fireEvent.press(screen.getByRole("button", { name: row }));
    await settle();
    expect(screen.getByText(page)).toBeTruthy();
  });

  it("reconnects now", async () => {
    const link = heldLink({ host: "Studio" });
    const retry = jest.spyOn(link, "retryNow");
    await show("kept", link);
    await open();
    await fireEvent.press(screen.getByRole("button", { name: "Reconnect" }));
    expect(retry).toHaveBeenCalled();
    expect(lastToast()).toBe("Reconnecting");
  });

  it("asks before signing out", async () => {
    const alert = jest.spyOn(Alert, "alert").mockImplementation(() => {});
    await show();
    await open();
    await fireEvent.press(screen.getByRole("button", { name: "Sign out" }));
    expect(alert).toHaveBeenCalledWith("Sign out of this phone?", "You can sign in again at any time.", expect.any(Array));
    alert.mockRestore();
  });

  it("with no account shows the computer the link reaches, and nothing of an account", async () => {
    const { asked } = await show(null);
    await open();
    expect(screen.getByRole("header", { name: "Account" })).toBeTruthy();
    expect(screen.getByText("Studio")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Sign out" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Manage computers" })).toBeNull();
    expect(asked).toEqual([]);
  });
});
