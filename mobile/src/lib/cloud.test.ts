import { type Access, accessLine, canAsk, canMake, type CloudMachine, diskLine, hours, isStarting, knockAnswer, limitLabel, machineLine, makeLine, type Usage, usageLine, GITHUB_TEXT } from "./cloud";

const access = (status: Access["status"], retry_at: number | null = null): Access => ({ status, requested_at: 1, decided_at: null, retry_at });
const machine = (over: Partial<CloudMachine> = {}): CloudMachine => ({
  label: "abcdefghijklmnop",
  name: "Cloud",
  running: false,
  snapshot: true,
  last_active: null,
  task_ms: 0,
  stopped: null,
  ...over,
});
const usage = (over: Partial<Usage> = {}): Usage => ({
  month: "2026-11",
  used_ms: 5.5 * 3_600_000,
  allowance_ms: 20 * 3_600_000,
  left_ms: 14.5 * 3_600_000,
  task_cap_ms: 2 * 3_600_000,
  stopped: null,
  message: null,
  ...over,
});

describe("cloud", () => {
  it("offers another environment while the plan has room, and one from a service that does not say", () => {
    const two = [machine(), machine({ label: "bbbbbbbbbbbbbbbb", name: "Cloud 2" })];
    expect(canMake([], null)).toBe(true);
    expect(canMake(two, usage({ max_machines: 3 }))).toBe(true);
    expect(canMake([...two, machine({ label: "cccccccccccccccc" })], usage({ max_machines: 3 }))).toBe(false);
    // Before the count was a number on the plan, an account had one.
    expect(canMake([machine()], usage())).toBe(false);
    expect(canMake([machine()], null)).toBe(false);
  });

  it("says how many environments there are of the plan's count", () => {
    expect(makeLine([], usage({ max_machines: 3 }))).toBe("Runs Arakun in the cloud, so sessions keep working with your computer off.");
    expect(makeLine([machine()], usage({ max_machines: 3 }))).toBe("1 of 3 made. They share this month's hours.");
  });

  it("says times as the service does", () => {
    expect(hours(60_000)).toBe("1 minute");
    expect(hours(45 * 60_000)).toBe("45 minutes");
    expect(hours(3_600_000)).toBe("1 hour");
    expect(hours(14.54 * 3_600_000)).toBe("14.5 hours");
    expect(usageLine(usage())).toBe("14.5 hours of 20 hours left this month");
  });

  it("lets an account ask until it has, or after a decline has cooled down", () => {
    expect(canAsk(access("none"))).toBe(true);
    expect(canAsk(access("pending"))).toBe(false);
    expect(canAsk(access("granted"))).toBe(false);
    expect(canAsk(access("declined", 200), 100)).toBe(false);
    expect(canAsk(access("declined", 100), 100)).toBe(true);
    expect(accessLine(access("declined", 100 + 3 * 86_400 - 5), 100)).toContain("3 days");
    expect(accessLine(access("pending"))).toContain("by hand");
  });

  it("says why an environment stopped", () => {
    expect(machineLine(machine({ running: true }), null)).toBe("Awake");
    expect(machineLine(machine(), null)).toContain("Asleep");
    expect(machineLine(machine({ snapshot: false }), null)).toContain("Starting");
    expect(machineLine(machine({ stopped: "task_cap" }), usage())).toBe("Stopped after 2 hours, the most one task may run. Wake it to go on.");
    const used = usage({ stopped: "allowance_used", message: "This account used its 20 hours of cloud time for this month." });
    expect(machineLine(machine({ stopped: "allowance_used" }), used)).toBe(used.message);
    expect(machineLine(machine({ stopped: "held" }), null)).toContain("Stopped");
  });

  it("says how long a sleeping environment's disk is kept, and when it was removed", () => {
    const kept = "Its disk is kept for 30 days while it sleeps. Each wake starts the 30 days again.";
    expect(diskLine(machine())).toBe(kept);
    // Stopped at a limit, it keeps its disk the same way.
    expect(diskLine(machine({ stopped: "allowance_used" }))).toBe(kept);
    expect(diskLine(machine({ running: true }))).toBeNull();
    expect(diskLine(machine({ snapshot: false }))).toBeNull();
    const gone = machine({ snapshot: false, disk_gone: true });
    expect(diskLine(gone)).toBe("It slept for 30 days, so its disk was removed. The next wake starts clean.");
    // It sleeps; it is not making its first start.
    expect(machineLine(gone, null)).toContain("Asleep");
    expect(isStarting(gone)).toBe(false);
    expect(isStarting(machine({ snapshot: false }))).toBe(true);
  });

  it("says a stop at the task cap with the machine's own run limit, not the plan's", () => {
    expect(machineLine(machine({ stopped: "task_cap", run_limit_minutes: 480, run_limit_default: false }), usage())).toBe(
      "Stopped after 8 hours, the most one task may run. Wake it to go on.",
    );
    expect(machineLine(machine({ stopped: "task_cap", run_limit_minutes: 45, run_limit_default: true }), null)).toContain("Stopped after 45 minutes");
    // No limit now: it stopped at the one it had before.
    expect(machineLine(machine({ stopped: "task_cap", run_limit_minutes: null, run_limit_default: false }), usage())).toBe(
      "Stopped at its run limit. Wake it to go on.",
    );
  });

  it("labels run limits", () => {
    expect([60, 120, 240, 480, null].map(limitLabel)).toEqual(["1 h", "2 h", "4 h", "8 h", "No limit"]);
    expect(limitLabel(45)).toBe("45 min");
  });

  it("reads the answer to a wake: up, nothing to wake, the service's sentence, or no answer", () => {
    expect(knockAnswer(200, { running: true })).toEqual({ up: true });
    expect(knockAnswer(403, { error: "This month's hours are used.", limit: "allowance_used" })).toEqual({ refused: "This month's hours are used." });
    expect(knockAnswer(429, { error: "Started too often." })).toEqual({ refused: "Started too often." });
    expect(knockAnswer(403, { error: "github required" })).toEqual({ refused: GITHUB_TEXT });
    // A computer of the person's own: 404, or 403 for an account without cloud access.
    expect(knockAnswer(404, { error: "no such cloud machine" })).toEqual({ none: true });
    expect(knockAnswer(403, { error: "this account has no access to cloud machines; ask for it at /cloud/access" })).toEqual({ none: true });
    expect(knockAnswer(503, { error: "Could not check how often this account starts cloud environments. Try again." })).toEqual({ refused: "Could not check how often this account starts cloud environments. Try again." });
    expect(knockAnswer(503, null)).toEqual({ refused: "Could not wake it. Try again." });
    expect(knockAnswer(500, null)).toEqual({ failed: true });
    expect(knockAnswer(401, { error: "not signed in" })).toEqual({ signedOut: true });
  });
});
