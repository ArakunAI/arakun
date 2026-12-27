// The secret card with the phone's keychain, over a server in memory. What it
// sends to the computer is what `sent` holds.
import { act, fireEvent, render, screen, within } from "@testing-library/react-native";
import { AccessibilityInfo } from "react-native";

import { pick } from "../../account/picked";
import { newId } from "../../lib/keychain/crypto";
import { LinkContext } from "../../lib/link";
import type { ClientMessage, Session } from "../../lib/model";
import { lastToast, toast } from "../../ui";
import { heldLink, type HeldLink } from "../demo";
import { LABEL, Pretend } from "../keychain/pretend";
import { KeychainScreen } from "../keychain/Keychain";
import { testAccount } from "../test-account";
import { Asks } from "./Asks";
import type { SecretRequest } from "./SecretParts";

const mockRouter = { canGoBack: () => true, back: jest.fn(), replace: jest.fn(), push: jest.fn() };
jest.mock("expo-router", () => ({ useRouter: () => mockRouter, useLocalSearchParams: () => ({}) }));
const mockKept = new Map<string, string>();
jest.mock("expo-secure-store", () => ({
  getItemAsync: async (k: string) => mockKept.get(k) ?? null,
  setItemAsync: async (k: string, v: string) => void mockKept.set(k, v),
  deleteItemAsync: async (k: string) => void mockKept.delete(k),
}));

let on: Pretend;
let link: HeldLink;
let kept: string | null;
let sent: ClientMessage[];
/** False: the computer is away, so nothing goes out. */
let linked: boolean;

beforeEach(() => {
  jest.clearAllMocks();
  mockKept.clear();
  // No motion: what folds is gone at once.
  jest.spyOn(AccessibilityInfo, "isReduceMotionEnabled").mockResolvedValue(true);
  on = new Pretend();
  kept = "kept";
  sent = [];
  linked = true;
  pick(null);
  toast("");
});

const settle = async () => {
  for (let i = 0; i < 80; i++) await act(async () => new Promise((r) => setImmediate(r)));
};
const press = async (name: string | RegExp, role: "button" | "switch" | "radio" = "button") => {
  await fireEvent.press(screen.getByRole(role, { name }));
  await settle();
};
const type = async (label: string, text: string) => {
  await fireEvent.changeText(screen.getByLabelText(label), text);
  await settle();
};
/** Both choices have a Keychain: the group says which one is meant. */
const choose = async (group: "Keep it" | "Where it comes from", name: string) => {
  await fireEvent.press(within(screen.getByLabelText(group)).getByRole("radio", { name }));
  await settle();
};
const button = (name: string) => screen.getByRole("button", { name });

const ask = (over: Partial<SecretRequest> = {}): SecretRequest => ({ id: 4, label: "Staging DB password", reason: "To run the migration.", fields: [{ name: "value", label: "Password" }], private: true, ...over });
const stripe = ask({ label: "Stripe test key", fields: [{ name: "value", label: "Key" }] });
const pair = ask({ label: "Staging DB", fields: [{ name: "user", label: "User" }, { name: "password", label: "Password" }] });

/** The part of the session's screen that asks, as SessionScreen has it. */
function Screen({ secret }: { secret: SecretRequest | null }) {
  const session = { loaded: true, id: "a", secret, entries: [] } as unknown as Session;
  const answer = (m: ClientMessage) => {
    if (linked) sent.push(m);
    return linked;
  };
  return <Asks session={session} place="p" onAnswer={answer} answered={[]} />;
}

let account: ReturnType<typeof testAccount>;
async function show(secret: SecretRequest) {
  account = testAccount(on.host, kept);
  link = heldLink({ session: { loaded: true, id: "a", secret, entries: [] } as unknown as Session });
  const tree = (r: SecretRequest | null) => (
    <account.Provider>
      <LinkContext.Provider value={link}>
        <Screen secret={r} />
      </LinkContext.Provider>
    </account.Provider>
  );
  const view = await render(tree(secret));
  await settle();
  return {
    /** The computer ends the request. */
    end: async () => {
      link.set({ session: { ...link.getState().session!, secret: null } });
      void view.rerender(tree(null));
    },
  };
}

/** Another device made the keychain and has these; this phone is in. */
async function having(...secrets: Partial<Parameters<typeof draft>[0]>[]) {
  const code = await on.laptop.make("Laptop");
  if (secrets.length) await on.laptop.change({ saveAll: secrets.map(draft) });
  const account = testAccount(on.host);
  const view = await render(
    <account.Provider>
      <KeychainScreen />
    </account.Provider>,
  );
  await settle();
  await press("Use the recovery code");
  await type("Recovery code", code);
  await press("Open the keychain");
  await view.unmount();
}
const draft = (over: object = {}) => ({ id: newId(), name: "Stripe test key", variable: "STRIPE_API_KEY", hosts: ["api.stripe.com"], value: "sk_test_had", cloud: "every" as const, computers: true, was: null, ...over });
const secrets = async () => {
  const s = await on.laptop.state();
  if (s.k !== "open") throw new Error(s.k);
  return s.contents.secrets;
};
const inCloud = () => pick({ label: LABEL, name: "lumen", pub: "" });
const answers = (...values: string[]) => ({ type: "secret", session: "a", id: 4, values });

describe("keeping it", () => {
  it("starts on Only this time, which answers and saves nothing", async () => {
    await having();
    await show(ask());
    expect(screen.getByRole("radio", { name: "Only this time" })).toBeChecked();
    expect(screen.getByText("The agent gets it for this. Next time you type it again.")).toBeTruthy();
    expect(screen.queryByText("This project")).toBeNull();
    await type("Password", "made-up");
    await press("Save");
    expect(sent).toEqual([answers("made-up")]);
    expect(await secrets()).toEqual([]);
  });

  it("saves a password for the computers only, without a host, and answers with its value", async () => {
    await having();
    await show(ask());
    await type("Password", "made-up");
    await choose("Keep it", "Keychain");
    expect(screen.getByText("Works on your computers only.")).toBeTruthy();
    expect(screen.queryByLabelText("Works at these hosts")).toBeNull();
    await press("Save");
    expect(await secrets()).toMatchObject([{ name: "Staging DB password", value: "made-up", variable: "", hosts: [], cloud: { only: [] }, computers: true }]);
    expect(sent).toEqual([answers("made-up")]);
  });

  it("fills in all of a key Arakun knows, and unfolds it under Change", async () => {
    await having();
    await show(stripe);
    await type("Key", "sk_test_made_up");
    expect(screen.getByText(/^This is a Stripe test key\. Save it to your keychain/)).toBeTruthy();
    await choose("Keep it", "Keychain");
    expect(screen.getByText("Works at api.stripe.com, on your computers and in every cloud environment.")).toBeTruthy();
    expect(screen.queryByLabelText("Variable")).toBeNull();
    await press("Change where it works");
    expect(screen.getByLabelText("Variable").props.value).toBe("STRIPE_API_KEY");
    expect(screen.getByLabelText("Works at these hosts").props.value).toBe("api.stripe.com");
    await press("Use it in cloud environments too", "switch");
    expect(screen.queryByLabelText("Variable")).toBeNull();
    await press("Use it in cloud environments too", "switch");
    await press("Less");
    await press("Save");
    expect(await secrets()).toMatchObject([{ variable: "STRIPE_API_KEY", hosts: ["api.stripe.com"], cloud: "every" }]);
  });

  it("shows the agent's hosts, and saves them only once the person took them", async () => {
    await having();
    await show(ask({ variable: "DATABASE_PASSWORD", hosts: ["api.example.com"] }));
    await type("Password", "made-up");
    await choose("Keep it", "Keychain");
    await press("Change where it works");
    await press("Use it in cloud environments too", "switch");
    expect(screen.getByLabelText("Variable").props.value).toBe("DATABASE_PASSWORD");
    expect(screen.getByLabelText("Works at these hosts").props.value).toBe("");
    expect(screen.getByText("The agent suggests api.example.com")).toBeTruthy();
    await press("Save");
    expect(screen.getByText("Add a host the secret may be sent to.")).toBeTruthy();
    expect([await secrets(), sent]).toEqual([[], []]);
    await press("Use api.example.com");
    expect(screen.queryByText(/^The agent suggests/)).toBeNull();
    await press("Save");
    expect(await secrets()).toMatchObject([{ hosts: ["api.example.com"], variable: "DATABASE_PASSWORD", cloud: "every" }]);
    expect(sent).toHaveLength(1);
  });

  it("saves several fields as one secret each, all or none", async () => {
    await having();
    await show(pair);
    await type("User", "octo");
    await type("Password", "måde-up");
    await choose("Keep it", "Keychain");
    await press("Save");
    expect(screen.getByText(/^A secret is one line of letters/)).toBeTruthy();
    expect([await secrets(), sent]).toEqual([[], []]);
    await type("Password", "made-up");
    await press("Save");
    expect((await secrets()).map((s) => [s.name, s.value])).toEqual([["Staging DB (User)", "octo"], ["Staging DB (Password)", "made-up"]]);
    expect(sent).toEqual([answers("octo", "made-up")]);
  });

  it("puts a new value in the place of one it has, which works where it did", async () => {
    await having({ hosts: ["shop.example.com"], variable: "SHOP_KEY" });
    await show(stripe);
    // It opens on the one you have.
    await choose("Where it comes from", "Value");
    await type("Key", "sk_test_newer");
    await choose("Keep it", "Keychain");
    expect(screen.getByText(/^Your keychain has a secret named Stripe test key\. This value takes its place\./)).toBeTruthy();
    expect(screen.queryByText(/^Works at/)).toBeNull();
    await press("Replace");
    expect(await secrets()).toMatchObject([{ name: "Stripe test key", value: "sk_test_newer", hosts: ["shop.example.com"], variable: "SHOP_KEY" }]);
    expect(sent).toEqual([answers("sk_test_newer")]);
  });

  it("answers later, and not with a second secret, when the computer was away", async () => {
    await having();
    linked = false;
    await show(ask());
    await type("Password", "made-up");
    await choose("Keep it", "Keychain");
    await press("Save");
    expect(screen.getByText("It is in your keychain, but the agent did not get it yet.")).toBeTruthy();
    linked = true;
    await press("Save");
    expect(await secrets()).toHaveLength(1);
    expect(sent).toEqual([answers("made-up")]);
  });

  it("says that the request ended meanwhile, and keeps the secret", async () => {
    await having();
    const { end } = await show(ask());
    await type("Password", "made-up");
    await choose("Keep it", "Keychain");
    on.line.first = end;
    await press("Save");
    expect(sent).toEqual([]);
    expect(lastToast()).toBe("The agent no longer asks for it. The secret is in your keychain.");
    expect(await secrets()).toHaveLength(1);
  });
});

describe("using one you have", () => {
  it("opens on the one the agent asks for", async () => {
    await having({}, { name: "npm token", variable: "", hosts: [], cloud: { only: [] }, value: "made-up-npm" }, { name: "Away", variable: "AWAY", computers: false });
    await show(stripe);
    expect(screen.getAllByRole("radio").map((r) => r.props.accessibilityLabel)).toEqual(["Keychain", "Value", "Stripe test key, api.stripe.com", "npm token, your computers only"]);
    expect(screen.getByText("Only this session gets it, for this.")).toBeTruthy();
    expect(screen.queryByText("Keep it")).toBeNull();
    await press("Use it");
    expect(sent).toEqual([answers("sk_test_had")]);
  });

  it("finds it by its variable, and leaves the choice to the person when nothing fits", async () => {
    await having({ name: "Shop" });
    await show(ask({ variable: "STRIPE_API_KEY" }));
    expect(screen.getByRole("radio", { name: "Shop, api.stripe.com" })).toBeChecked();
    await screen.unmount();
    await show(ask());
    expect(screen.getByRole("radio", { name: "Value" })).toBeChecked();
  });

  it("does not take the field away from someone who types", async () => {
    await having({});
    on.line.down = true;
    await show(stripe);
    await type("Key", "sk_");
    on.line.down = false;
    await choose("Keep it", "Keychain");
    await press("Try again");
    expect(screen.getByLabelText("Key").props.value).toBe("sk_");
    expect(screen.getByRole("radio", { name: "Value" })).toBeChecked();
  });
});

describe("a keychain that is not ready", () => {
  const typedInto = async (secret = ask()) => {
    const view = await show(secret);
    await type("Password", "made-up");
    await choose("Keep it", "Keychain");
    return view;
  };
  const stuck = (words: RegExp | string) => {
    expect(screen.getByText(words)).toBeTruthy();
    expect(button("Save")).toBeDisabled();
    expect(screen.queryByLabelText("Name")).toBeNull();
    expect(screen.getByLabelText("Password").props.value).toBe("made-up");
  };

  it("is made with the first secret, and then shows its recovery code", async () => {
    await typedInto();
    expect(screen.getByText(/^You have no keychain yet\. Arakun makes one, encrypted on this phone/)).toBeTruthy();
    await press("Make it and save");
    expect(sent).toEqual([answers("made-up")]);
    expect(on.line.kept).not.toBeNull();
    expect(mockRouter.push).toHaveBeenCalledWith("/settings/keychain");
  });

  it("needs a sign-in first", async () => {
    kept = null;
    await typedInto();
    stuck("Sign in to your Arakun account to use a keychain. What you typed stays here.");
    await press("Sign in");
    expect(mockRouter.push).toHaveBeenCalledWith("/signin");
    // The other choice works.
    await choose("Keep it", "Only this time");
    await press("Save");
    expect(sent).toEqual([answers("made-up")]);
  });

  it("goes on by itself once this phone was let in", async () => {
    const code = await on.laptop.make("Laptop");
    await typedInto();
    stuck(/^This phone cannot open your keychain yet/);
    await press("Open Keychain");
    expect(mockRouter.push).toHaveBeenCalledWith("/settings/keychain");
    // On that page, over this card: one keychain for all screens of a session.
    await screen.rerender(
      <account.Provider>
        <LinkContext.Provider value={link}>
          <Screen secret={ask()} />
          <KeychainScreen />
        </LinkContext.Provider>
      </account.Provider>,
    );
    await settle();
    await press("Use the recovery code");
    await type("Recovery code", code);
    await press("Open the keychain");
    expect(screen.queryByText(/^This phone cannot open your keychain yet/)).toBeNull();
    expect(screen.getByLabelText("Password").props.value).toBe("made-up");
    expect(button("Save")).toBeEnabled();
  });

  it("says why it could not be read, and tries again", async () => {
    await having();
    on.line.down = true;
    await typedInto();
    stuck(/The server is busy\. What you typed stays here\.$/);
    on.line.down = false;
    await press("Try again");
    expect(button("Save")).toBeEnabled();
  });
});

describe("an agent in a cloud environment", () => {
  beforeEach(inCloud);

  it("gets a placeholder, never the value", async () => {
    await having();
    await on.laptop.change({ trust: LABEL });
    await show(ask({ hosts: ["api.example.com"] }));
    await type("Password", "made-up");
    await choose("Keep it", "Keychain");
    // Its hosts are asked for at once, and there is no leaving the environment out.
    expect(screen.getByText("Works at the hosts below, on your computers and in every cloud environment.")).toBeTruthy();
    expect(screen.queryByRole("switch")).toBeNull();
    await type("Works at these hosts", "db.example.com");
    await press("Save");
    expect(on.given.at(-1)).toMatchObject([{ variable: "STAGING_DB_PASSWORD", hosts: ["db.example.com"], value: "made-up" }]);
    expect(sent).toEqual([answers(on.placeholders.STAGING_DB_PASSWORD)]);
    expect(JSON.stringify(sent)).not.toContain("made-up");
  });

  it("gets the placeholder of one you have", async () => {
    await having({});
    await on.laptop.change({ trust: LABEL });
    await show(stripe);
    await press("Use it");
    expect(sent).toEqual([answers(on.placeholders.STRIPE_API_KEY)]);
    expect(JSON.stringify(sent)).not.toContain("sk_test_had");
  });

  it("has to be unlocked first", async () => {
    await having({});
    await show(stripe);
    // None of them reaches it, so none is offered.
    expect(screen.queryByRole("radio", { name: "Value" })).toBeNull();
    await type("Key", "sk_test_made_up");
    await choose("Keep it", "Keychain");
    expect(screen.getByText("lumen does not get your secrets yet. Unlock it first. It then gets the others too.")).toBeTruthy();
    expect(button("Save")).toBeDisabled();
    await press("Open lumen");
    expect(mockRouter.push).toHaveBeenCalledWith({ pathname: "/computers/[label]", params: { label: LABEL } });
    expect(on.given).toEqual([]);
  });

  it("gets nothing of a new keychain by itself", async () => {
    await show(ask());
    await type("Password", "made-up");
    await choose("Keep it", "Keychain");
    expect(screen.getByText(/^You have no keychain yet\. Make one first, then unlock lumen\./)).toBeTruthy();
    expect(button("Save")).toBeDisabled();
  });

  it("does not replace a secret it would not get", async () => {
    await having({ cloud: { only: [] } });
    await on.laptop.change({ trust: LABEL });
    await show(stripe);
    await type("Key", "sk_test_newer");
    await choose("Keep it", "Keychain");
    expect(screen.getByText(/^Your keychain has a secret named Stripe test key, and lumen does not get it\./)).toBeTruthy();
    expect(button("Replace")).toBeDisabled();
    await type("Name", "Stripe key for lumen");
    expect(button("Save")).toBeEnabled();
  });

  it("is told before the save when another secret has the variable there", async () => {
    await having({ name: "Chosen", value: "made-up-chosen", cloud: { only: [LABEL] } });
    await on.laptop.change({ trust: LABEL });
    await show(stripe);
    await type("Key", "sk_test_newer");
    await choose("Keep it", "Keychain");
    await press("Save");
    expect(screen.getByText(/^The cloud environment would not get it/)).toBeTruthy();
    expect(await secrets()).toHaveLength(1);
    expect(sent).toEqual([]);
  });
});
