// The cloud environments on the native app: the scenarios of the phone page's
// components/CloudGroup.test.tsx and the cloud ones of routes/computers.test.tsx.
// The page shows a refusal under its row; here it is a toast.
import { act, fireEvent, render, screen } from "@testing-library/react-native";
import { Alert, Linking } from "react-native";

import type { Request } from "../account/client";
import { pick } from "../account/picked";
import { type Access, CLOUD_PRIVACY_URL, CLOUD_TERMS_URL, type CloudMachine, type Usage } from "../lib/cloud";
import { lastToast } from "../ui";
import { CloudGroup, useCloud } from "./CloudGroup";
import { Computers } from "./Computers";
import { testAccount } from "./test-account";

const mockRouter = { canGoBack: () => true, back: jest.fn(), replace: jest.fn(), push: jest.fn() };
jest.mock("expo-router", () => ({ useRouter: () => mockRouter }));

let access: Access;
let machines: CloudMachine[];
let usage: Usage | null;
let flags: string[];
let computers: object[];
/** What the next change answers, in place of the service's success. */
let answer: [number, object] | null;
let sent: { path: string; method: string; body: unknown }[];

const cloud = (over: Partial<CloudMachine> = {}): CloudMachine => ({
  label: "abcdefghijklmnop",
  name: "Cloud",
  running: false,
  snapshot: true,
  last_active: null,
  task_ms: 0,
  stopped: null,
  ...over,
});

/** The account host, cloud routes included: GET answers the state; a change answers `answer`, else what the service would. */
function host(r: Request): [number, string] {
  const path = new URL(r.url).pathname;
  const json = (status: number, v: unknown): [number, string] => [status, JSON.stringify(v)];
  if (r.method !== "GET") {
    const body = r.body ? JSON.parse(r.body) : undefined;
    sent.push({ path, method: r.method, body });
    if (answer) return json(answer[0], answer[1]);
    if (path === "/cloud/access") {
      access = { ...access, status: "pending", requested_at: 2 };
      return json(201, access);
    }
    if (path === "/cloud/machines") {
      const made = cloud({ snapshot: false });
      machines = [...machines, made];
      return json(201, made);
    }
    return [204, ""];
  }
  if (path === "/me") return json(200, { github_id: 1, login: "octo", flags, plan: "free", notices: [] });
  if (path === "/machines") return json(200, computers);
  if (path === "/cloud/access") return json(200, access);
  if (path === "/cloud/machines") return json(200, machines);
  if (path === "/cloud/usage") return usage ? json(200, usage) : [503, ""];
  return [404, ""];
}

beforeEach(() => {
  sent = [];
  answer = null;
  flags = [];
  computers = [];
  access = { status: "none", requested_at: null, decided_at: null, retry_at: null, terms: "2026-12-03" };
  machines = [];
  usage = { month: "2026-11", used_ms: 0, allowance_ms: 20 * 3_600_000, left_ms: 20 * 3_600_000, task_cap_ms: 2 * 3_600_000, stopped: null, message: null };
  pick(null);
});

async function settle() {
  for (let i = 0; i < 12; i++) await act(async () => {});
}

function Group({ flagged }: { flagged: boolean }) {
  return <CloudGroup cloud={useCloud(flagged)} />;
}

async function mount(flagged: boolean) {
  const account = testAccount(host);
  const view = await render(
    <account.Provider>
      <Group flagged={flagged} />
    </account.Provider>,
  );
  await settle();
  return { ...account, view };
}

const press = async (name: string | RegExp) => {
  await fireEvent.press(screen.getByRole("button", { name }));
  await settle();
};

describe("asking for access", () => {
  it("asks without the flag, with the reason typed, agreeing to the terms named", async () => {
    const { asked } = await mount(false);
    await fireEvent.changeText(screen.getByLabelText("What you would use it for"), "  long refactors  ");
    await press("Ask for access");
    expect(screen.getByText(/You asked for access/)).toBeTruthy();
    expect(sent).toEqual([{ path: "/cloud/access", method: "POST", body: { reason: "long refactors", terms: "2026-12-03" } }]);
    expect(screen.queryByRole("button", { name: "Ask for access" })).toBeNull();
    expect(lastToast()).toBe("Asked for access");
    expect(asked.some((r) => r.url.endsWith("/cloud/machines"))).toBe(false);
  });

  it("opens the terms and the privacy text it agrees to", async () => {
    const open = jest.spyOn(Linking, "openURL").mockResolvedValue(undefined);
    await mount(false);
    expect(screen.getByText(/Asking means you agree/)).toBeTruthy();
    await press("Read the terms");
    await press("Read what is kept");
    expect(open.mock.calls).toEqual([[CLOUD_TERMS_URL], [CLOUD_PRIVACY_URL]]);
    open.mockRestore();
  });

  it("sends no terms to a service that names none", async () => {
    access = { status: "none", requested_at: null, decided_at: null, retry_at: null };
    await mount(false);
    await press("Ask for access");
    expect(sent).toEqual([{ path: "/cloud/access", method: "POST", body: {} }]);
  });

  it("asks again with the terms in force after they changed", async () => {
    access = { ...access, terms: "2026-01-01" };
    await mount(false);
    // The terms change after the app read them.
    access = { ...access, terms: "2026-12-03" };
    answer = [409, { error: "The terms for cloud environments changed. Read them again, then ask." }];
    await press("Ask for access");
    expect(lastToast()).toBe("The terms for cloud environments changed. Read them again, then ask.");
    answer = null;
    await press("Ask for access");
    expect(sent.map((s) => (s.body as { terms?: string }).terms)).toEqual(["2026-01-01", "2026-12-03"]);
  });

  it("says when a declined account may ask again", async () => {
    access = { status: "declined", requested_at: 1, decided_at: 2, retry_at: Date.now() / 1000 + 86_400 - 5 };
    await mount(false);
    expect(screen.getByText("Not this time. You can ask again in 1 day.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Ask for access" })).toBeNull();
  });

  it("says a GitHub account is needed instead of asking", async () => {
    access = { ...access, github: false };
    await mount(false);
    expect(screen.getByText(/need a GitHub account linked/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Ask for access" })).toBeNull();
  });
});

describe("the environments", () => {
  it("says a GitHub account is needed when making one is refused for it", async () => {
    answer = [403, { error: "github required" }];
    await mount(true);
    await press("Make one");
    expect(lastToast()).toMatch(/need a GitHub account linked/);
  });

  it("makes one and shows the hours left", async () => {
    await mount(true);
    expect(screen.getByText("20 hours of 20 hours left this month")).toBeTruthy();
    await press("Make one");
    expect(screen.getByText(/Starting/)).toBeTruthy();
    expect(sent).toEqual([{ path: "/cloud/machines", method: "POST", body: {} }]);
  });

  it("lists every environment by name, and makes another while the plan has room", async () => {
    machines = [cloud({ name: "Builder" }), cloud({ label: "bbbbbbbbbbbbbbbb", name: "Cloud 2", running: true })];
    usage = { ...usage!, max_machines: 3 };
    await mount(true);
    expect(screen.getByText("Builder")).toBeTruthy();
    expect(screen.getByText("2 of 3 made. They share this month's hours.")).toBeTruthy();
    await press("Make another");
    expect(sent).toEqual([{ path: "/cloud/machines", method: "POST", body: {} }]);
  });

  it("offers no new environment once the account has the plan's count", async () => {
    machines = [cloud(), cloud({ label: "bbbbbbbbbbbbbbbb", name: "Cloud 2" }), cloud({ label: "cccccccccccccccc", name: "Cloud 3" })];
    usage = { ...usage!, max_machines: 3 };
    await mount(true);
    expect(screen.getByText("Cloud 3")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Make/ })).toBeNull();
  });

  it("says the service's reason when it refuses another, and reads the list again so one made elsewhere shows", async () => {
    machines = [cloud()];
    usage = { ...usage!, max_machines: 2 };
    answer = [403, { error: "This account has 2 cloud environments, the most it may have. Remove one to make another." }];
    await mount(true);
    machines = [cloud(), cloud({ label: "bbbbbbbbbbbbbbbb", name: "Cloud 2" })];
    await press("Make another");
    expect(lastToast()).toMatch(/the most it may have/);
    expect(screen.getByText("Cloud 2")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Make another" })).toBeNull();
  });

  it("opens each on a screen of its own, and says why it stopped", async () => {
    machines = [cloud({ stopped: "task_cap" })];
    await mount(true);
    await press(/^Cloud, Stopped after 2 hours, the most one task may run\. Wake it to go on\./);
    expect(mockRouter.push).toHaveBeenCalledWith({ pathname: "/computers/[label]", params: { label: "abcdefghijklmnop" } });
    expect(sent).toEqual([]);
  });

  it("shows nothing where cloud environments are not set up", async () => {
    const bare = testAccount(() => [503, JSON.stringify({ error: "cloud machines are not set up here" })]);
    const empty = await render(
      <bare.Provider>
        <Group flagged />
      </bare.Provider>,
    );
    await settle();
    expect(empty.toJSON()).toBeNull();
  });
});

describe("on the Computers screen", () => {
  const server = { label: "abcdefghijklmnop", name: "Cloud", pub: "C", kind: "server", last_seen_at: 1 };

  async function show() {
    flags = ["cloud"];
    const account = testAccount(host);
    await render(
      <account.Provider>
        <Computers />
      </account.Provider>,
    );
    await settle();
  }

  it("deletes the cloud environment, not only its place on the account, when its row is removed", async () => {
    computers = [{ label: "mmmmmmmmmmmmmmmm", name: "MacBook Pro", pub: "A", online: true }, server];
    machines = [cloud()];
    const alert = jest.spyOn(Alert, "alert");
    await show();
    expect(screen.getByText(/^Cloud environment · /)).toBeTruthy();
    await press("Edit computers");
    await press("Remove Cloud");
    expect(alert).toHaveBeenCalledWith("Remove Cloud? Its files and sessions go with it.", undefined, expect.any(Array));
    const buttons = alert.mock.calls[0][2] as { text: string; onPress?: () => void }[];
    await act(async () => buttons.find((b) => b.text === "Remove")!.onPress!());
    await settle();
    expect(sent).toEqual([{ path: "/cloud/machines/abcdefghijklmnop", method: "DELETE", body: undefined }]);
    alert.mockRestore();
  });
});
