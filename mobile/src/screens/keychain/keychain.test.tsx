// The keychain's screens over a server in memory, with a second device that
// is the library alone.
import { act, fireEvent, render, screen } from "@testing-library/react-native";
import { Alert, AppState } from "react-native";

import { useKeepUp } from "../../account/keychain";
import type { Request } from "../../account/client";
import type { CloudKeychain, CloudMachine } from "../../lib/cloud";
import { newId } from "../../lib/keychain/crypto";
import { Keychain } from "../../lib/keychain/keychain";
import { ACCOUNT, Drawer, Line } from "../../lib/keychain/pretend";
import { lastToast } from "../../ui";
import { CloudEnvironment } from "../CloudEnvironment";
import { testAccount } from "../test-account";
import { KeychainScreen } from "./Keychain";
import { SecretScreen } from "./SecretForm";

const LABEL = "abcdefghijklmnop";
let mockParams: Record<string, string> = {};
const mockRouter = { canGoBack: () => true, back: jest.fn(), replace: jest.fn(), push: jest.fn() };
jest.mock("expo-router", () => ({ useRouter: () => mockRouter, useLocalSearchParams: () => mockParams }));
const mockKept = new Map<string, string>();
jest.mock("expo-secure-store", () => ({
  getItemAsync: async (k: string) => mockKept.get(k) ?? null,
  setItemAsync: async (k: string, v: string) => void mockKept.set(k, v),
  deleteItemAsync: async (k: string) => void mockKept.delete(k),
}));
const mockCopied = jest.fn(async (_: string) => true);
jest.mock("expo-clipboard", () => ({ setStringAsync: (t: string) => mockCopied(t) }));

AppState.currentState = "active";
const alert = jest.spyOn(Alert, "alert").mockImplementation(() => {});

let line: Line;
let laptop: Keychain;
let machine: CloudMachine;
let has: CloudKeychain;
/** The secrets given to the environment, newest last. */
let given: { name: string; variable: string; value: string }[][];

async function host(r: Request): Promise<[number, string]> {
  const path = new URL(r.url).pathname;
  const body = r.body ? JSON.parse(r.body) : undefined;
  const json = (v: unknown, status = 200): [number, string] => [status, JSON.stringify(v)];
  switch (`${r.method} ${path}`) {
    case "GET /me":
      return json({ github_id: ACCOUNT, login: "octo", flags: ["cloud"], notices: [] });
    case "GET /keychain":
      return line.down ? json({ error: "The server is busy." }, 503) : json(await line.read());
    case "PUT /keychain":
      return (await line.save(body)) ? json({}) : json({ error: "stale" }, 409);
    case "DELETE /keychain":
      return line.delete().then(() => [204, ""]);
    case "POST /keychain/devices":
      return line.join(body.sig_pub, body.enc_pub, body.name).then(() => json({}, 201));
    case "GET /cloud/machines":
      return json([{ ...machine, keychain: has.state }]);
    case `GET /cloud/machines/${LABEL}/keychain`:
      return json(has);
    case `PUT /cloud/machines/${LABEL}/keychain`:
      given.push(body.secrets);
      has = { state: "unlocked", secrets: body.secrets.map(({ value: _, ...s }: { value: string }) => s), at: Math.floor(Date.now() / 1000) };
      return json({ keychain: has, applied: true });
    case `DELETE /cloud/machines/${LABEL}/keychain`:
      has = { state: "locked", secrets: [], at: null };
      return json(has);
  }
  if (r.method === "DELETE" && path.startsWith("/keychain/devices/")) return line.withdraw(path.split("/").pop()!).then(() => [204, ""]);
  return json({ error: "not found" }, 404);
}

beforeEach(() => {
  jest.clearAllMocks();
  mockKept.clear();
  mockParams = {};
  line = new Line();
  laptop = new Keychain(ACCOUNT, line, new Drawer());
  machine = { label: LABEL, name: "lumen", running: true, snapshot: true, last_active: null, task_ms: 0, stopped: null };
  has = { state: "locked", secrets: [], at: null };
  given = [];
});

async function settle() {
  for (let i = 0; i < 60; i++) await act(async () => new Promise((r) => setImmediate(r)));
}

async function show(Screen: () => React.ReactNode) {
  const account = testAccount(host);
  const view = await render(
    <account.Provider>
      <Screen />
    </account.Provider>,
  );
  await settle();
  return view;
}

const press = async (name: string | RegExp, role: "button" | "switch" = "button") => {
  await fireEvent.press(screen.getByRole(role, { name }));
  await settle();
};
const type = async (label: string, text: string) => fireEvent.changeText(screen.getByLabelText(label), text);
async function answerWith(text: string) {
  const buttons = alert.mock.calls.at(-1)![2] as { text: string; onPress?: () => void }[];
  await act(async () => buttons.find((b) => b.text === text)!.onPress!());
  await settle();
}
const numbers = () => screen.getByLabelText(/^The numbers: /).props.accessibilityLabel.replace(/^The numbers: /, "").replace(/ /g, "").split(",");
const stripe = (part = {}) => ({ id: newId(), name: "Stripe test key", variable: "STRIPE_API_KEY", hosts: ["api.stripe.com"], value: "sk_test_laptop", cloud: "every" as const, computers: true, was: null, ...part });

/** This phone made the keychain, and the person kept the code. */
async function madeHere() {
  const view = await show(KeychainScreen);
  await press("Make a keychain");
  await press("I wrote it down", "switch");
  await press("Done");
  await view.unmount();
}

describe("the keychain's page", () => {
  it("makes one and shows its recovery code until it is kept", async () => {
    await show(KeychainScreen);
    await press("Make a keychain");
    expect(screen.getByRole("button", { name: "Done" })).toBeDisabled();
    await press("Copy");
    const code = mockCopied.mock.calls[0][0];
    expect(code).toMatch(/^([0-9A-Z]{4} ?){8}$/);
    await press("Done");
    expect(screen.getByText("No secrets yet")).toBeTruthy();
    expect(screen.queryByText(new RegExp(code.slice(0, 9)))).toBeNull();
    // The code opens it elsewhere.
    await laptop.recover(code, "Laptop");
    expect((await laptop.state()).k).toBe("open");
  });

  it("asks to join, and opens once both devices compared the numbers", async () => {
    await laptop.make("Laptop");
    const view = await show(KeychainScreen);
    await press("Ask to join");
    await screen.findByLabelText(/^The numbers: /);
    const there = await laptop.state();
    if (there.k !== "open") throw new Error(there.k);
    expect(numbers()).toEqual(there.waiting[0].numbers);
    await press("They match");
    expect(await screen.findByText(/^Now approve this phone/)).toBeTruthy();
    await laptop.approve(there.waiting[0].id);
    await view.unmount();
    await show(KeychainScreen);
    expect(screen.getByText("This phone")).toBeTruthy();
    expect(screen.getByText("Laptop")).toBeTruthy();
  });

  it("lets another device in after its numbers, and removes it with a new code", async () => {
    await madeHere();
    await laptop.askToJoin("Laptop");
    await show(KeychainScreen);
    await screen.findByRole("button", { name: "Compare the numbers of Laptop" });
    await press("Compare the numbers of Laptop");
    const there = await laptop.state();
    if (there.k !== "waiting") throw new Error(there.k);
    expect(numbers()).toEqual(there.numbers);
    await laptop.numbersMatch(there.numbers);
    await press("They match");
    expect((await laptop.state()).k).toBe("open");
    await press("Remove Laptop");
    await answerWith("Remove");
    expect(screen.getByText(/^Laptop can no longer open your keychain/)).toBeTruthy();
    expect(await laptop.state()).toEqual({ k: "outside", why: "removed" });
  });

  it("opens with the recovery code, and says when it is wrong", async () => {
    const code = await laptop.make("Laptop");
    await show(KeychainScreen);
    await press("Use the recovery code");
    await type("Recovery code", "0000 0000");
    await press("Open the keychain");
    expect(screen.getByText(/^That code does not open the keychain/)).toBeTruthy();
    await type("Recovery code", code.toLowerCase());
    await press("Open the keychain");
    expect(screen.getByText("Approved devices")).toBeTruthy();
  });

  it("deletes it everywhere, and first takes back what environments have", async () => {
    await madeHere();
    has = { state: "unlocked", secrets: [], at: 1 };
    await show(KeychainScreen);
    await press("Delete keychain");
    await answerWith("Delete");
    expect(line.kept).toBeNull();
    expect(has.state).toBe("locked");
    expect(screen.getByRole("button", { name: "Make a keychain" })).toBeTruthy();
  });

  it("says why it could not be read, and reads it again", async () => {
    line.down = true;
    await show(KeychainScreen);
    expect(screen.getByText("Could not read your keychain")).toBeTruthy();
    line.down = false;
    await press("Try again");
    expect(screen.getByRole("button", { name: "Make a keychain" })).toBeTruthy();
  });
});

describe("a secret", () => {
  const contents = async () => {
    const s = await laptop.state();
    if (s.k !== "open") throw new Error(s.k);
    return s.contents;
  };
  beforeEach(async () => {
    const code = await laptop.make("Laptop");
    const view = await show(KeychainScreen);
    await press("Use the recovery code");
    await type("Recovery code", code);
    await press("Open the keychain");
    await view.unmount();
  });

  it("fills in what a known key is for, and is saved for the other devices", async () => {
    await show(SecretScreen);
    expect(screen.getByLabelText("Value").props.secureTextEntry).toBe(true);
    await type("Value", "sk_test_phone");
    expect(screen.getByLabelText("Name").props.value).toBe("Stripe test key");
    await type("Name", "Shop");
    await press(/^Every cloud environment/, "switch");
    await press("lumen", "switch");
    await press("Save");
    expect(mockRouter.back).toHaveBeenCalled();
    expect((await contents()).secrets).toMatchObject([{ name: "Shop", value: "sk_test_phone", variable: "STRIPE_API_KEY", hosts: ["api.stripe.com"], cloud: { only: [LABEL] }, computers: true }]);
  });

  it("says what is wrong with it and stays open", async () => {
    await show(SecretScreen);
    await type("Value", "x");
    await type("Name", "X");
    await type("Works at these hosts", "localhost");
    await type("Variable", "X");
    await press("Save");
    expect(screen.getByText(/^localhost is not a host/)).toBeTruthy();
    expect(mockRouter.back).not.toHaveBeenCalled();
  });

  it("keeps its value when edited without one, and says when another device changed it too", async () => {
    const s = stripe();
    await laptop.change({ save: s });
    mockParams = { id: s.id };
    await show(SecretScreen);
    expect(screen.queryByDisplayValue("sk_test_laptop")).toBeNull();
    await laptop.change({ save: { ...s, value: "sk_test_newer", was: null } });
    await type("Name", "Shop");
    // The same second counts as the same change.
    const secrets = (await contents()).secrets;
    jest.spyOn(Date, "now").mockReturnValue((secrets[0].changed + 5) * 1000);
    await laptop.change({ save: { ...s, value: "sk_test_newest", was: null } });
    await press("Save");
    jest.restoreAllMocks();
    expect((await contents()).secrets).toMatchObject([{ name: "Shop", value: "sk_test_newest" }]);
    expect(lastToast()).toMatch(/^Another device changed Shop/);
  });
});

describe("a cloud environment", () => {
  const Kept = () => {
    useKeepUp();
    return null;
  };
  beforeEach(() => {
    mockParams = { label: LABEL };
  });

  it("asks before the first secrets, gives them, takes one back and locks", async () => {
    await madeHere();
    await show(CloudEnvironment);
    expect(screen.getByText("New to your keychain")).toBeTruthy();
    expect(given).toEqual([]);
    await press("Unlock lumen");
    expect(given).toEqual([[]]);
    expect(screen.getByText("None of your secrets are for this environment.")).toBeTruthy();
    await press("Lock lumen");
    expect(has.state).toBe("locked");
    expect(screen.getByText("New to your keychain")).toBeTruthy();
  });

  it("gets a secret back only when the person gives it back", async () => {
    const code = await laptop.make("Laptop");
    const s = stripe();
    await laptop.change({ save: s });
    await laptop.change({ trust: LABEL });
    const view = await show(KeychainScreen);
    await press("Use the recovery code");
    await type("Recovery code", code);
    await press("Open the keychain");
    await view.unmount();
    // The app is open: it gives what the keychain has, without a question.
    await show(Kept);
    expect(given).toMatchObject([[{ variable: "STRIPE_API_KEY", value: "sk_test_laptop" }]]);
    await show(CloudEnvironment);
    const before = given.length;
    await press("Take back Stripe test key");
    expect(given.at(-1)).toEqual([]);
    await press("Give back Stripe test key");
    expect(given.at(-1)).toMatchObject([{ variable: "STRIPE_API_KEY" }]);
    // Once for each, though the secret changed just now.
    expect(given).toHaveLength(before + 2);
  });

  it("gets nothing by itself when nobody unlocked it", async () => {
    await madeHere();
    await show(Kept);
    expect(given).toEqual([]);
  });

  it("says that this phone cannot open the keychain", async () => {
    await laptop.make("Laptop");
    await show(CloudEnvironment);
    await press(/^This phone cannot open your keychain/);
    expect(mockRouter.push).toHaveBeenCalledWith("/settings/keychain");
  });
});
