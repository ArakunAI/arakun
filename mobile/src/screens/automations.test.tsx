// The two automation screens: every computer's rows with their switches, and
// one automation's History with Run now; and what they say instead.
import { act, fireEvent, renderRouter, screen } from "expo-router/testing-library";
import { Text } from "react-native";

import { pick, pickedComputer } from "../account/picked";
import { closeAll } from "../account/pool";
import type { AutomationRow, AutomationRun } from "../lib/automations";
import { LinkContext } from "../lib/link";
import type { LinkState } from "../lib/model";
import { tokens } from "../theme";
import { lastToast, LOADING_DELAY_MS } from "../ui";
import { Automation, ranLine } from "./Automation";
import { Automations } from "./Automations";
import { heldLink, type HeldLink } from "./demo";
import { testAccount } from "./test-account";

const now = Math.floor(Date.now() / 1000);
const studio = { label: "aaaaaaaaaaaaaaaa", name: "Studio", pub: "A", kind: "app", online: true };
const box = { label: "bbbbbbbbbbbbbbbb", name: "Build box", pub: "B", kind: "server", online: true };
const air = { label: "cccccccccccccccc", name: "Air", pub: "C", kind: "app", online: false, last_seen_at: now - 86_400 };

const row = (id: number, name: string, over: Partial<AutomationRow> = {}): AutomationRow => ({
  id,
  name,
  trigger: "Daily at 09:00",
  project: "arakun",
  computer: "Studio",
  on: true,
  by_hand: false,
  needs_pull: false,
  last: null,
  ...over,
});
const run = (id: number, state: string, over: Partial<AutomationRun> = {}): AutomationRun => ({ id, state, at: now - 600, cause: "schedule", ...over });

const fix = row(1, "Fix failing checks", { needs_pull: true, last: run(9, "waiting", { session: "s1" }) });
const nightly = row(2, "Nightly tests", { last: run(8, "failed", { ended: now - 540, why: "Stopped at step 2: exit code 1" }) });
const byHand = row(3, "Run the tests", { by_hand: true, trigger: "By hand", project: "storefront" });

const mockStates: Record<string, Partial<LinkState>> = {};
const mockLinks: Record<string, HeldLink> = {};
jest.mock("../account/relay", () => ({
  relayLink: (computer: { label: string; name: string }) => {
    const { heldLink } = jest.requireActual("./demo") as typeof import("./demo");
    const link = heldLink({ host: computer.name, ...mockStates[computer.label] });
    link.retryNow = jest.fn();
    mockLinks[computer.label] = link;
    return link;
  },
}));

async function settle() {
  for (let i = 0; i < 12; i++) await act(async () => {});
}

async function show(url: string, computers: object[] | [number, string]) {
  const answer = typeof computers[0] === "number" ? (computers as [number, string]) : ([200, JSON.stringify(computers)] as [number, string]);
  const account = testAccount({ "/machines": answer });
  const { Slot } = jest.requireActual("expo-router");
  // The app always has the picked computer's link; these screens hold their own.
  const picked = heldLink();
  await renderRouter(
    {
      _layout: () => (
        <account.Provider>
          <LinkContext.Provider value={picked}>
            <Slot />
          </LinkContext.Provider>
        </account.Provider>
      ),
      index: () => <Text>the list</Text>,
      "automations/index": Automations,
      "automations/[id]": Automation,
      "s/[session]": () => <Text>a session</Text>,
    },
    { initialUrl: url },
  );
  await settle();
}

const sent = (c: { label: string }) => mockLinks[c.label].sent;
/** Past the wait before a spinner shows. */
const late = () => act(async () => void jest.advanceTimersByTime(LOADING_DELAY_MS));

beforeEach(() => {
  closeAll();
  pick(null);
  for (const m of [mockLinks, mockStates]) for (const k of Object.keys(m)) delete m[k];
  mockStates[studio.label] = { automations: { list: [fix, nightly, byHand] } };
  mockStates[box.label] = { automations: { list: [], cannot: "server" } };
});

describe("the list of automations", () => {
  it("groups the rows by computer and project, and says what each other computer has instead", async () => {
    await show("/automations", [studio, box, air]);
    for (const name of ["Studio · arakun", "Studio · storefront", "Build box", "Air"]) expect(screen.getByRole("header", { name })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Fix failing checks, Daily at 09:00, Waiting on you" })).toBeTruthy();
    expect(screen.getByRole("button", { name: /^Nightly tests, Daily at 09:00, Failed / })).toBeTruthy();
    expect(screen.getByText("Build box needs an Arakun update to run automations")).toBeTruthy();
    expect(screen.getByText("Can't be reached. Last seen 1d ago")).toBeTruthy();
    // A computer that is off is not reached, which would wake a cloud environment.
    expect(Object.keys(mockLinks)).toEqual([studio.label, box.label]);
    expect(sent(studio)).toContainEqual({ type: "automations" });
  });

  it("turns one off at once and tells its computer; one that runs by hand has no switch", async () => {
    await show("/automations", [studio]);
    await fireEvent.press(screen.getByRole("switch", { name: "Nightly tests" }));
    expect(sent(studio)).toContainEqual({ type: "automation_on", id: 2, on: false });
    expect(screen.getByRole("switch", { name: "Nightly tests" })).not.toBeChecked();
    expect(screen.queryByRole("switch", { name: "Run the tests" })).toBeNull();
  });

  it("says why one can't start, until it is turned off", async () => {
    const short = row(4, "Poll the queue", { trigger: "Every minute", never: "Every 5 minutes is the most often" });
    mockStates[studio.label] = { automations: { list: [row(5, "Keep up with main", { needs_github: true }), short] } };
    await show("/automations", [studio]);
    expect(screen.getByRole("button", { name: "Keep up with main, Daily at 09:00, Needs GitHub" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Poll the queue, Every 5 minutes is the most often, Not run yet" })).toBeTruthy();
    await fireEvent.press(screen.getByRole("switch", { name: "Poll the queue" }));
    expect(screen.getByRole("button", { name: "Poll the queue, Every minute, Off" })).toBeTruthy();
  });

  it("keeps the rows of a computer that went away, without their switches working", async () => {
    await show("/automations", [studio]);
    await act(async () => mockLinks[studio.label].set({ connected: false }));
    expect(screen.getByRole("header", { name: "Studio · arakun · can't be reached" })).toBeTruthy();
    expect(screen.getByRole("switch", { name: "Nightly tests" })).toBeDisabled();
  });

  it("says when there is nothing: none made, an older Arakun, a computer or an account not reached", async () => {
    mockStates[studio.label] = { automations: { list: [] } };
    await show("/automations", [studio]);
    expect(screen.getByRole("header", { name: "No automations yet" })).toBeTruthy();
    await act(async () => mockLinks[studio.label].set({ automations: { list: [], cannot: "old" } }));
    expect(screen.getByRole("header", { name: "Update Arakun on Studio to see its automations here" })).toBeTruthy();
    await act(async () => mockLinks[studio.label].set({ automations: null, connected: false, pcOffline: now - 60 }));
    expect(screen.getByRole("header", { name: "Couldn't reach Studio" })).toBeTruthy();
    await fireEvent.press(screen.getByRole("button", { name: "Try again" }));
    expect(mockLinks[studio.label].retryNow).toHaveBeenCalled();
    await act(async () => mockLinks[studio.label].set({ connected: true, pcOffline: null }));
    await late();
    expect(screen.getByLabelText("Reading automations")).toBeTruthy();
  });

  it("says when the account did not answer", async () => {
    await show("/automations", [500, ""]);
    expect(screen.getByRole("header", { name: "Your computers didn't load" })).toBeTruthy();
  });
});

describe("one automation", () => {
  const url = (id: number) => `/automations/${id}?on=${studio.label}`;
  const runs = [run(9, "running", { at: now - 240, session: "s1" }), run(8, "failed", { ended: now - 540, why: "Stopped at step 2: exit code 1", cause: "event", event: "New commits on main" })];

  it("shows its history, and opens the session a run started on its computer", async () => {
    await show(url(2), [studio, box]);
    expect(sent(studio)).toContainEqual({ type: "automation", id: 2 });
    await act(async () => mockLinks[studio.label].set({ automation: { id: 2, runs } }));
    expect(screen.getByRole("header", { name: "Nightly tests" })).toBeTruthy();
    expect(screen.getByText(/New commits on main · 1m Stopped at step 2: exit code 1$/)).toBeTruthy();
    await fireEvent.press(screen.getByRole("button", { name: /^Running, / }));
    await settle();
    expect(screen.getByText("a session")).toBeTruthy();
    expect(pickedComputer()?.label).toBe(studio.label);
    expect(sent(studio)).toContainEqual({ type: "open", session: "s1" });
    // The computer hears that the history left the screen.
    expect(sent(studio)).toContainEqual({ type: "automations_close" });
  });

  it("runs it now, once, and says why when nothing ran", async () => {
    await show(url(2), [studio]);
    const press = () => fireEvent.press(screen.getByRole("button", { name: "Run now" }));
    await press();
    await press();
    expect(sent(studio).filter((m) => (m as { type: string }).type === "automation_run")).toEqual([{ type: "automation_run", id: 2 }]);
    await act(async () => mockLinks[studio.label].emit({ type: "ran", id: 2, run: run(10, "skipped", { why: "The last run was still going" }) }));
    expect(lastToast()).toBe("Skipped: The last run was still going");
    expect(screen.getByRole("button", { name: "Run now" })).toBeEnabled();
    expect(ranLine({ type: "ran", id: 2, run: run(10, "running") })).toBe("");
    expect(ranLine({ type: "ran", id: 2, error: "disk full" })).toBe("disk full");
  });

  it("says On or Off as its switch stands, before and after a flip", async () => {
    mockStates[studio.label] = { automations: { list: [nightly, { ...fix, on: false }] } };
    await show("/automations/1", [studio]);
    expect(screen.getByRole("switch", { name: "Off, Daily at 09:00" })).not.toBeChecked();
    expect(screen.queryByText("On")).toBeNull();
    await show("/automations/2", [studio]);
    await fireEvent.press(screen.getByRole("switch", { name: "On, Daily at 09:00" }));
    expect(screen.getByRole("switch", { name: "Off, Daily at 09:00" })).not.toBeChecked();
    expect(screen.queryByText("On")).toBeNull();
    await fireEvent.press(screen.getByRole("switch", { name: "Off, Daily at 09:00" }));
    expect(screen.getByRole("switch", { name: "On, Daily at 09:00" })).toBeChecked();
  });

  it("leaves one that needs a pull request to the computer", async () => {
    await show(url(1), [studio]);
    expect(screen.getByRole("button", { name: "Run now" })).toBeDisabled();
    expect(screen.getByText(/where you choose the pull request/)).toBeTruthy();
    // Its switch works all the same.
    expect(screen.getByRole("switch", { name: "On, Daily at 09:00" })).toBeEnabled();
  });

  it("says what keeps it from starting, and still runs it by hand", async () => {
    mockStates[studio.label] = { automations: { list: [row(5, "Keep up with main", { needs_github: true, trigger: "When main gets new commits" })] } };
    await show(url(5), [studio]);
    expect(screen.getByText("Needs GitHub")).toBeTruthy();
    await fireEvent.press(screen.getByRole("button", { name: "Run now" }));
    expect(sent(studio)).toContainEqual({ type: "automation_run", id: 5 });
  });

  describe("one that merges a pull request", () => {
    const ran = { type: "automation_run", id: 6 };
    const hold = () => screen.queryByRole("button", { name: "Hold to merge #64, or press twice" });
    const holdFor = async (ms: number) => {
      await fireEvent(hold()!, "pressIn");
      await act(async () => void jest.advanceTimersByTime(ms));
    };
    beforeEach(async () => {
      mockStates[studio.label] = { automations: { list: [row(6, "Merge when green", { merges: 64 })] } };
      await show(url(6), [studio]);
      await fireEvent.press(screen.getByRole("button", { name: "Run now" }));
    });

    it("asks first, and runs once the yes is held", async () => {
      expect(screen.getByRole("header", { name: "Merge #64 now?" })).toBeTruthy();
      expect(screen.getByText("Run now does not wait for its checks.")).toBeTruthy();
      await holdFor(tokens.motion.hold - 1);
      expect(sent(studio)).not.toContainEqual(ran);
      await act(async () => void jest.advanceTimersByTime(1));
      expect(sent(studio).filter((m) => (m as { type: string }).type === "automation_run")).toEqual([ran]);
      expect(hold()).toBeNull();
    });

    it("runs nothing after a tap or Cancel", async () => {
      await holdFor(200);
      await fireEvent(hold()!, "pressOut");
      await fireEvent.press(screen.getByRole("button", { name: "Cancel" }));
      await act(async () => void jest.advanceTimersByTime(tokens.motion.hold * 2));
      expect(hold()).toBeNull();
      expect(sent(studio)).not.toContainEqual(ran);
    });

    it("takes the question back when it would merge another one, or the computer goes", async () => {
      await holdFor(200);
      await act(async () => mockLinks[studio.label].set({ automations: { list: [row(6, "Merge when green", { merges: 65 })] } }));
      await act(async () => void jest.advanceTimersByTime(tokens.motion.hold));
      expect(screen.queryByRole("header", { name: /^Merge #/ })).toBeNull();
      await fireEvent.press(screen.getByRole("button", { name: "Run now" }));
      expect(screen.getByRole("header", { name: "Merge #65 now?" })).toBeTruthy();
      await act(async () => mockLinks[studio.label].set({ connected: false }));
      expect(screen.queryByRole("header", { name: /^Merge #/ })).toBeNull();
      await act(async () => {
        mockLinks[studio.label].set({ connected: true });
        mockLinks[studio.label].emit({ type: "linked" });
      });
      expect(screen.queryByRole("header", { name: /^Merge #/ })).toBeNull();
      expect(sent(studio)).not.toContainEqual(ran);
    });
  });

  it("says when it was removed, or its computer can't be reached", async () => {
    await show(url(99), [studio]);
    expect(screen.getByRole("header", { name: "This automation was removed" })).toBeTruthy();
  });

  it("says when its computer is off", async () => {
    await show(`/automations/2?on=${air.label}`, [studio, air]);
    expect(screen.getByRole("header", { name: "Couldn't reach Air" })).toBeTruthy();
    expect(screen.getByText("Last seen 1d ago")).toBeTruthy();
  });
});
