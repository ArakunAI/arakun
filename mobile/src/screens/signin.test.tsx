// Signing in on the native app, through the routes: GitHub's device flow, a
// mailed code, and the gate that keeps a signed-out phone on Sign in.
import { act, fireEvent, renderRouter, screen } from "expo-router/testing-library";
import { Linking, Text } from "react-native";

import { AccountProvider } from "../account/AccountProvider";
import { AccountClient, type Request } from "../account/client";
import { ACCOUNT_HOST } from "../account/host";
import { AccountSession, type SessionStore } from "../account/session";
import RootLayout from "../app/_layout";
import { onTestDevice } from "../../modules/testlab";
import { SignIn } from "./SignIn";

jest.mock("../../modules/testlab", () => ({ onTestDevice: jest.fn(() => false) }));
jest.mock("../ui/fonts", () => ({ useKitFonts: () => true }));
// The gate reads the stored session through the real layout; the other tests pass their own.
jest.mock("../account/store", () => ({
  secureSessionStore: { load: jest.fn(), save: jest.fn(async () => true) },
  pickedComputerStore: { load: jest.fn(async () => null), save: jest.fn(async () => true) },
  noticeWantStore: { load: jest.fn(async () => null), save: jest.fn(async () => true) },
  pushKeysStore: { load: jest.fn(async () => null), save: jest.fn(async () => true) },
  crashConsentStore: { load: jest.fn(async () => "0"), save: jest.fn(async () => true) },
}));

const signInBody = JSON.stringify({ session: "s3cret", session_id: "a1", github_id: 7, login: "octocat" });
const deviceCode = JSON.stringify({ device_code: "dc", user_code: "ABCD-1234", verification_uri: "https://github.com/login/device", expires_in: 900, interval: 1 });

function memoryStore(value: string | null = null): SessionStore & { value: string | null } {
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

/** A session on a host that answers each address from `routes`, in turn when given a list. */
function sessionOn(routes: Record<string, [number, string] | [number, string][]>, store = memoryStore()) {
  const asked: Request[] = [];
  const client = new AccountClient(ACCOUNT_HOST, async (r) => {
    asked.push(r);
    const at = routes[r.url];
    const [status, text] = (Array.isArray(at?.[0]) ? (at as [number, string][]).shift() : (at as [number, string] | undefined)) ?? [404, ""];
    return { status, text };
  });
  return { asked, store, open: () => AccountSession.open(client, store) };
}

function signInRoutes(open: () => Promise<AccountSession>) {
  const Layout = ({ children }: { children?: React.ReactNode }) => <AccountProvider open={open}>{children}</AccountProvider>;
  return renderRouter(
    {
      _layout: () => {
        const { Slot } = jest.requireActual("expo-router");
        return (
          <Layout>
            <Slot />
          </Layout>
        );
      },
      signin: SignIn,
      computers: () => <Text>Computers screen</Text>,
      index: () => <Text>Home</Text>,
    },
    { initialUrl: "/signin" },
  );
}

/**
 * Lets the async work run (reading the stored session, the calls to the host)
 * until `look` finds what it looks for. Works with fake timers too, which
 * findBy's polling does not drive here.
 */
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
/** Waits for the stored session to be read and the first control to show. */
const ready = () => until(() => screen.getByRole("button", { name: "Sign in with GitHub" }));

afterEach(() => jest.useRealTimers());

describe("signing in with GitHub", () => {
  it("shows the code, opens GitHub, and goes to the computers once GitHub says yes", async () => {
    jest.useFakeTimers();
    const open = jest.spyOn(Linking, "openURL").mockResolvedValue(undefined);
    const host = sessionOn({
      "https://github.com/login/device/code": [200, deviceCode],
      "https://github.com/login/oauth/access_token": [
        [200, JSON.stringify({ error: "authorization_pending" })],
        [200, JSON.stringify({ access_token: "gho_x" })],
      ],
      [`${ACCOUNT_HOST}/auth/github`]: [200, signInBody],
    });
    await signInRoutes(host.open);
    await ready();
    await fireEvent.press(screen.getByRole("button", { name: "Sign in with GitHub" }));
    await until(() => screen.getByText("ABCD-1234"));
    expect(screen.getByLabelText("Code A B C D - 1 2 3 4")).toBeTruthy();
    expect(screen.getByText("Waiting for GitHub…")).toBeTruthy();
    await fireEvent.press(screen.getByRole("button", { name: "Open GitHub" }));
    expect(open).toHaveBeenCalledWith("https://github.com/login/device");

    await act(async () => {
      await jest.advanceTimersByTimeAsync(1000);
    });
    await act(async () => {
      await jest.advanceTimersByTimeAsync(1000);
    });
    await until(() => screen.getByText("Computers screen"));
    expect(host.store.value).toBe("s3cret");
    const signIn = host.asked.find((r) => r.url.endsWith("/auth/github"))!;
    expect(JSON.parse(signIn.body!)).toMatchObject({ access_token: "gho_x", kind: "ios" });
    open.mockRestore();
  });

  it("goes back to the start on Cancel, and a late answer from GitHub changes nothing", async () => {
    jest.useFakeTimers();
    const host = sessionOn({
      "https://github.com/login/device/code": [200, deviceCode],
      "https://github.com/login/oauth/access_token": [200, JSON.stringify({ access_token: "gho_x" })],
      [`${ACCOUNT_HOST}/auth/github`]: [200, signInBody],
    });
    await signInRoutes(host.open);
    await ready();
    await fireEvent.press(screen.getByRole("button", { name: "Sign in with GitHub" }));
    await fireEvent.press(await until(() => screen.getByRole("button", { name: "Cancel" })));
    expect(screen.getByRole("button", { name: "Sign in with GitHub" })).toBeTruthy();
    await act(async () => {
      await jest.advanceTimersByTimeAsync(2000);
    });
    expect(screen.queryByText("Computers screen")).toBeNull();
    expect(host.store.value).toBeNull();
  });

  it("says what went wrong and offers to start again", async () => {
    const host = sessionOn({ "https://github.com/login/device/code": [400, JSON.stringify({ error_description: "The client is not set up." })] });
    await signInRoutes(host.open);
    await ready();
    await fireEvent.press(screen.getByRole("button", { name: "Sign in with GitHub" }));
    expect(await until(() => screen.getByRole("alert"))).toHaveTextContent("The server answered: The client is not set up.");
    expect(screen.getByRole("button", { name: "Sign in with GitHub" })).toBeEnabled();
  });
});

describe("signing in with a mailed code", () => {
  it("sends the code to the address, then signs in with it", async () => {
    const host = sessionOn({
      [`${ACCOUNT_HOST}/auth/email`]: [204, ""],
      [`${ACCOUNT_HOST}/auth/email/verify`]: [200, signInBody],
    });
    await signInRoutes(host.open);
    await ready();
    expect(screen.getByRole("button", { name: "Email me a code" })).toBeDisabled();
    await fireEvent.changeText(screen.getByLabelText("Email address"), " rik@example.com ");
    await fireEvent.press(screen.getByRole("button", { name: "Email me a code" }));
    await until(() => screen.getByText("We sent a six-digit code to rik@example.com. Type it here."));
    expect(screen.getByRole("button", { name: "Sign in" })).toBeDisabled();
    await fireEvent.changeText(screen.getByLabelText("Code"), "123 456");
    await fireEvent.press(screen.getByRole("button", { name: "Sign in" }));
    await until(() => screen.getByText("Computers screen"));
    expect(host.store.value).toBe("s3cret");
    expect(JSON.parse(host.asked[1].body!)).toMatchObject({ email: "rik@example.com", code: "123456", kind: "ios" });
  });

  it("says a wrong code in the server's words and keeps the address", async () => {
    const host = sessionOn({
      [`${ACCOUNT_HOST}/auth/email`]: [204, ""],
      [`${ACCOUNT_HOST}/auth/email/verify`]: [401, JSON.stringify({ error: "That code is not right." })],
    });
    await signInRoutes(host.open);
    await ready();
    await fireEvent.changeText(screen.getByLabelText("Email address"), "rik@example.com");
    await fireEvent.press(screen.getByRole("button", { name: "Email me a code" }));
    await fireEvent.changeText(await until(() => screen.getByLabelText("Code")), "000000");
    await fireEvent.press(screen.getByRole("button", { name: "Sign in" }));
    expect(await until(() => screen.getByRole("alert"))).toHaveTextContent("The server answered: That code is not right.");
    expect(screen.getByText("We sent a six-digit code to rik@example.com. Type it here.")).toBeTruthy();
    await fireEvent.press(screen.getByRole("button", { name: "Use another address" }));
    expect(screen.getByLabelText("Email address")).toBeTruthy();
  });

  it("asks for no code on one of Google's test devices", async () => {
    jest.mocked(onTestDevice).mockReturnValueOnce(true);
    const host = sessionOn({ [`${ACCOUNT_HOST}/auth/email`]: [204, ""] });
    await signInRoutes(host.open);
    await ready();
    await fireEvent.changeText(screen.getByLabelText("Email address"), "rik@example.com");
    await fireEvent.press(screen.getByRole("button", { name: "Email me a code" }));
    expect(await until(() => screen.getByRole("alert"))).toHaveTextContent("This is a Google test device, so no code was sent.");
    expect(host.asked).toEqual([]);
  });
});

describe("the gate", () => {
  const { secureSessionStore, pickedComputerStore } = jest.requireMock("../account/store") as {
    secureSessionStore: { load: jest.Mock };
    pickedComputerStore: { load: jest.Mock };
  };
  const gateRoutes = {
    _layout: RootLayout,
    index: () => <Text>Home</Text>,
    signin: SignIn,
    new: () => <Text>New</Text>,
    "s/[session]": () => <Text>A session</Text>,
    computers: () => <Text>Computers screen</Text>,
    usage: () => <Text>Plan limits</Text>,
    settings: () => <Text>Settings</Text>,
  };

  it("keeps a phone with no session on Sign in", async () => {
    secureSessionStore.load.mockResolvedValue(null);
    await renderRouter(gateRoutes, { initialUrl: "/" });
    expect(await ready()).toBeTruthy();
    expect(screen.queryByText("Home")).toBeNull();
  });

  it("lets a phone with a kept session in, to its computers while none is picked", async () => {
    secureSessionStore.load.mockResolvedValue("kept");
    await renderRouter(gateRoutes, { initialUrl: "/" });
    expect(await until(() => screen.getByText("Computers screen"))).toBeTruthy();
  });

  it("opens the list of the computer picked last", async () => {
    secureSessionStore.load.mockResolvedValue("kept");
    pickedComputerStore.load.mockResolvedValueOnce(JSON.stringify({ label: "aaaaaaaaaaaaaaaa", name: "Studio", pub: "AAAA" }));
    await renderRouter(gateRoutes, { initialUrl: "/" });
    expect(await until(() => screen.getByText("Home"))).toBeTruthy();
  });
});
