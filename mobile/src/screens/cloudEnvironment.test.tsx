// The screens of one cloud environment: its own, its checkpoints and its hosts.
import { act, fireEvent, render, screen } from "@testing-library/react-native";
import { Alert, Linking } from "react-native";

import type { Request } from "../account/client";
import type { Checkpoints, CloudMachine } from "../lib/cloud";
import { lastToast } from "../ui";
import { CloudCheckpoints } from "./CloudCheckpoints";
import { CloudEnvironment } from "./CloudEnvironment";
import { CloudNetwork } from "./CloudNetwork";
import { testAccount } from "./test-account";

const mockRouter = { canGoBack: () => true, back: jest.fn(), replace: jest.fn(), push: jest.fn() };
jest.mock("expo-router", () => ({ useRouter: () => mockRouter, useLocalSearchParams: () => ({ label: "abcdefghijklmnop" }) }));

const LABEL = "abcdefghijklmnop";
const PATH = `/cloud/machines/${LABEL}`;
let machine: CloudMachine | null;
let checkpoints: Checkpoints | null;
let hosts: { hosts: string[] | null } | null;
/** What the next change answers, in place of the service's success. */
let answer: [number, object] | null;
let sent: { path: string; method: string; body: unknown; wait?: number }[];

function host(r: Request): [number, string] {
  const path = new URL(r.url).pathname;
  const json = (status: number, v: unknown): [number, string] => [status, JSON.stringify(v)];
  const missing = json(404, { error: "not found" });
  if (r.method !== "GET") {
    const body = r.body ? JSON.parse(r.body) : undefined;
    sent.push({ path, method: r.method, body, ...(r.wait ? { wait: r.wait } : {}) });
    if (answer) return json(answer[0], answer[1]);
    if (path === `${PATH}/run-limit`) {
      machine = { ...machine!, run_limit_minutes: body.minutes, run_limit_default: false };
      return json(200, machine);
    }
    if (path === `${PATH}/size`) return json(200, (machine = { ...machine!, size: body.size }));
    if (path === `${PATH}/allowed-hosts`) return json(200, (hosts = body));
    if (path === `${PATH}/preview`) return json(200, { url: "https://5173-x.preview.example/?t=1" });
    if (path === `${PATH}/checkpoints`) {
      checkpoints!.checkpoints = [{ id: "new-1", name: body.name, at: Date.now(), size: 5e6 }, ...checkpoints!.checkpoints];
      return json(201, {});
    }
    if (path === "/cloud/machines") return json(201, { ...machine, label: "bbbbbbbbbbbbbbbb", name: "Cloud 2" });
    if (r.method === "DELETE" && path === PATH) machine = null;
    return [204, ""];
  }
  if (path === "/me") return json(200, { github_id: 1, login: "octo", flags: ["cloud"], plan: "free", notices: [] });
  if (path === "/cloud/machines") return json(200, machine ? [machine] : []);
  if (path === "/cloud/usage") return json(200, { month: "2026-12", used_ms: 0, allowance_ms: 72e6, left_ms: 72e6, task_cap_ms: 72e5, stopped: null, message: null });
  if (path === `${PATH}/checkpoints`) return checkpoints ? json(200, checkpoints) : missing;
  if (path === `${PATH}/allowed-hosts`) return hosts ? json(200, hosts) : missing;
  return missing;
}

const alert = jest.spyOn(Alert, "alert").mockImplementation(() => {});

beforeEach(() => {
  jest.clearAllMocks();
  sent = [];
  answer = null;
  machine = { label: LABEL, name: "Cloud", running: true, snapshot: true, last_active: null, task_ms: 0, stopped: null, run_limit_minutes: 120, run_limit_default: true };
  checkpoints = {
    checkpoints: [
      { id: "a-1", name: "Login works", at: Date.now() - 2 * 3_600_000, size: 73_400_000 },
      { id: "b-2", name: null, at: Date.now() - 3_600_000, size: 71_000_000 },
    ],
    max: 5,
  };
  hosts = { hosts: ["api.stripe.com"] };
});

async function settle() {
  for (let i = 0; i < 12; i++) await act(async () => {});
}

async function show(Screen: () => React.ReactNode) {
  const account = testAccount(host);
  await render(
    <account.Provider>
      <Screen />
    </account.Provider>,
  );
  await settle();
}

const press = async (name: string | RegExp) => {
  await fireEvent.press(screen.getByRole("button", { name }));
  await settle();
};

/** Presses a button of the question asked last. */
async function answerWith(text: string) {
  const buttons = alert.mock.calls.at(-1)![2] as { text: string; onPress?: () => void }[];
  await act(async () => buttons.find((b) => b.text === text)!.onPress!());
  await settle();
}

describe("its own screen", () => {
  it("says what each page holds, and opens them", async () => {
    await show(CloudEnvironment);
    expect(screen.getByRole("header", { name: "Cloud" })).toBeTruthy();
    await press("Checkpoints, 1 of 5");
    await press("Network, Only 1 host");
    expect(mockRouter.push.mock.calls.map(([to]) => to.pathname)).toEqual(["/computers/[label]/checkpoints", "/computers/[label]/network"]);
  });

  it("has no row for what the service does not have", async () => {
    checkpoints = null;
    hosts = null;
    machine = { ...machine!, run_limit_minutes: undefined };
    await show(CloudEnvironment);
    expect(screen.getByRole("button", { name: /^Open a preview/ })).toBeTruthy();
    for (const name of [/^Checkpoints/, /^Network/, /^Sleep after/]) expect(screen.queryByRole("button", { name })).toBeNull();
  });

  it("opens a preview of the port typed", async () => {
    const open = jest.spyOn(Linking, "openURL").mockResolvedValue(undefined);
    await show(CloudEnvironment);
    await press(/^Open a preview/);
    await fireEvent.changeText(screen.getByLabelText("Port"), "7474");
    expect(screen.getByRole("button", { name: "Open" })).toBeDisabled();
    await fireEvent.changeText(screen.getByLabelText("Port"), "3000");
    await press("Open");
    expect(sent).toEqual([{ path: `${PATH}/preview`, method: "POST", body: { port: 3000 } }]);
    expect(open).toHaveBeenCalledWith("https://5173-x.preview.example/?t=1");
    open.mockRestore();
  });

  it("opens nothing but a web page, and says why a preview is refused", async () => {
    const open = jest.spyOn(Linking, "openURL").mockResolvedValue(undefined);
    await show(CloudEnvironment);
    for (const [reply, says] of [
      [[200, { url: "file:///etc/passwd" }], "Could not open the preview. Try again."],
      [[503, { error: "Previews are not set up here." }], "Previews are not set up here."],
    ] as [[number, object], string][]) {
      answer = reply;
      await press(/^Open a preview/);
      await press("Open");
      expect(lastToast()).toBe(says);
    }
    expect(open).not.toHaveBeenCalled();
    open.mockRestore();
  });

  it("wakes one that sleeps, which has no preview until then, and waits longer than for other calls", async () => {
    machine = { ...machine!, running: false };
    await show(CloudEnvironment);
    expect(screen.getByRole("button", { name: /^Open a preview/ })).toBeDisabled();
    await press("Wake");
    expect(sent).toEqual([{ path: `${PATH}/wake`, method: "POST", body: undefined, wait: 300_000 }]);
  });

  it("offers no wake while the month's hours are used", async () => {
    machine = { ...machine!, running: false, stopped: "allowance_used" };
    await show(CloudEnvironment);
    expect(screen.queryByRole("button", { name: "Wake" })).toBeNull();
    expect(screen.getByRole("button", { name: "Remove" })).toBeTruthy();
  });

  it("says the service's reason when a stop fails", async () => {
    answer = [404, { error: "no such cloud machine" }];
    await show(CloudEnvironment);
    await press("Stop");
    expect(lastToast()).toBe("no such cloud machine");
  });

  it("goes back once it is removed, after asking", async () => {
    await show(CloudEnvironment);
    await press("Remove");
    expect(alert.mock.calls[0][0]).toBe("Remove Cloud? Its files and sessions go with it.");
    expect(sent).toEqual([]);
    await answerWith("Remove");
    expect(sent).toEqual([{ path: PATH, method: "DELETE", body: undefined }]);
    expect(mockRouter.back).toHaveBeenCalledTimes(1);
  });

  it("says when there is no such environment", async () => {
    machine = null;
    await show(CloudEnvironment);
    expect(screen.getByText("No such cloud environment")).toBeTruthy();
  });

  it("offers no size from a service without sizes", async () => {
    await show(CloudEnvironment);
    expect(screen.queryByText("Size")).toBeNull();
  });

  it("chooses a size, and says when it counts while it is awake", async () => {
    machine = { ...machine!, size: "standard", running_size: "standard" };
    await show(CloudEnvironment);
    await press("Size, Standard");
    expect(screen.getByText("1 vCPU, 6 GiB of memory")).toBeTruthy();
    expect(screen.queryByText(/until it sleeps/)).toBeNull();
    await press(/^Large/);
    expect(sent).toEqual([{ path: `${PATH}/size`, method: "PUT", body: { size: "large" } }]);
    expect(screen.getByRole("button", { name: /^Large/ })).toBeSelected();
    expect(screen.getByText("Runs as Standard until it sleeps. The next wake uses Large.")).toBeTruthy();
  });

  it("keeps the size when a change is refused", async () => {
    machine = { ...machine!, running: false, size: "large", running_size: null };
    answer = [403, { error: "blocked" }];
    await show(CloudEnvironment);
    await press("Size, Large");
    await press(/^Extra large/);
    expect(lastToast()).toBe("blocked");
    expect(screen.getByRole("button", { name: /^Large/ })).toBeSelected();
  });

  it("marks the plan's run limit until the owner picks one", async () => {
    await show(CloudEnvironment);
    await press("Sleep after, 2 h");
    expect(screen.getByRole("button", { name: "2 h (plan default)" })).toBeSelected();
    await press("8 h");
    expect(sent).toEqual([{ path: `${PATH}/run-limit`, method: "PUT", body: { minutes: 480 } }]);
    await press("Sleep after, 8 h");
    expect(screen.getByRole("button", { name: "8 h" })).toBeSelected();
    expect(screen.queryByText(/plan default/)).toBeNull();
  });

  it("gives a plan default the owner cannot choose its own row, and keeps the choice when a change is refused", async () => {
    machine = { ...machine!, run_limit_minutes: 45 };
    answer = [400, { error: "expected a run limit" }];
    await show(CloudEnvironment);
    await press("Sleep after, 45 min");
    await press("4 h");
    expect(lastToast()).toBe("expected a run limit");
    expect(screen.getByRole("button", { name: "45 min (plan default)" })).toBeSelected();
  });
});

describe("its checkpoints", () => {
  it("lists them, and saves another under the name typed", async () => {
    await show(CloudCheckpoints);
    expect(screen.getByText("2h ago · 73 MB")).toBeTruthy();
    expect(screen.getByText("1h ago · kept until the next one")).toBeTruthy();
    await press(/^Save a checkpoint/);
    await fireEvent.changeText(screen.getByLabelText("Name this checkpoint"), " Before the refactor ");
    await press("Save");
    expect(sent).toEqual([{ path: `${PATH}/checkpoints`, method: "POST", body: { name: "Before the refactor" }, wait: 300_000 }]);
    expect(screen.getByText("Before the refactor")).toBeTruthy();
    expect(screen.getByRole("header", { name: "2 of 5 kept" })).toBeTruthy();
  });

  it("keeps the name when a save is refused", async () => {
    answer = [409, { error: "An agent is working." }];
    await show(CloudCheckpoints);
    await press(/^Save a checkpoint/);
    await fireEvent.changeText(screen.getByLabelText("Name this checkpoint"), "Later");
    await press("Save");
    expect(lastToast()).toBe("An agent is working.");
    await press(/^Save a checkpoint/);
    expect(screen.getByDisplayValue("Later")).toBeTruthy();
  });

  it("saves no more than the plan allows; the one from before a restore does not count", async () => {
    checkpoints!.max = 1;
    await show(CloudCheckpoints);
    expect(screen.getByRole("button", { name: "Save a checkpoint, Remove one to keep another." })).toBeDisabled();
  });

  it("restores after saying what does not come back", async () => {
    await show(CloudCheckpoints);
    await press("Actions for Login works");
    await press(/^Restore/);
    expect(alert.mock.calls[0][0]).toBe("Restore Login works?");
    expect(alert.mock.calls[0][1]).toMatch(/goes to sleep and starts again[^]*Installed packages go/);
    expect(sent).toEqual([]);
    await answerWith("Restore");
    expect(sent).toEqual([{ path: `${PATH}/checkpoints/a-1/restore`, method: "POST", body: undefined, wait: 300_000 }]);
  });

  it("forks one into another environment and opens it", async () => {
    await show(CloudCheckpoints);
    await press("Actions for Login works");
    await press(/^Fork/);
    expect(sent).toEqual([{ path: "/cloud/machines", method: "POST", body: { from: { label: LABEL, checkpoint: "a-1" } } }]);
    expect(lastToast()).toBe("Made Cloud 2");
    expect(mockRouter.push).toHaveBeenCalledWith({ pathname: "/computers/[label]", params: { label: "bbbbbbbbbbbbbbbb" } });
  });

  it("removes one after asking", async () => {
    await show(CloudCheckpoints);
    await press("Actions for Before the last restore");
    await press("Remove");
    expect(alert.mock.calls[0][0]).toBe("Remove Before the last restore?");
    await answerWith("Remove");
    expect(sent).toEqual([{ path: `${PATH}/checkpoints/b-2`, method: "DELETE", body: undefined }]);
  });
});

describe("its hosts", () => {
  const lists = () => sent.map((s) => (s.body as { hosts: string[] | null }).hosts);

  it("adds and removes one", async () => {
    await show(CloudNetwork);
    await fireEvent.changeText(screen.getByLabelText("Add a host"), " *.Example.com ");
    await press("Add");
    await press("Remove api.stripe.com");
    expect(lists()).toEqual([["api.stripe.com", "*.example.com"], ["*.example.com"]]);
    expect(screen.queryByText("api.stripe.com")).toBeNull();
  });

  it("keeps the list when the switch goes off and on again", async () => {
    await show(CloudNetwork);
    const flip = async () => {
      await fireEvent.press(screen.getByRole("switch"));
      await settle();
    };
    await flip();
    expect(screen.getByRole("switch")).not.toBeChecked();
    expect(screen.queryByLabelText("Add a host")).toBeNull();
    await flip();
    expect(lists()).toEqual([null, ["api.stripe.com"]]);
  });

  it("says why a host is refused, and keeps what was typed", async () => {
    answer = [400, { error: "not a host: a b" }];
    await show(CloudNetwork);
    await fireEvent.changeText(screen.getByLabelText("Add a host"), "a b");
    await press("Add");
    expect(lastToast()).toBe("not a host: a b");
    expect(screen.getByDisplayValue("a b")).toBeTruthy();
    expect(screen.getByText("api.stripe.com")).toBeTruthy();
  });
});
