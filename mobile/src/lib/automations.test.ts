// The automations as core/src/phone/automations.rs writes them
// (test/automations/wire.json), and the words for their runs.
import wire from "../../test/automations/wire.json";
import { heldLink } from "../screens/demo";
import { blocked, byProject, dayAndTime, howLong, lastLine, runLine, runMark, runWord, watchAutomations, type AutomationHistory, type AutomationRow, type AutomationRun } from "./automations";
import { emptyLink, reduce, type ServerMessage } from "./model";

const at = (h: number, m = 0, day = 27) => new Date(2026, 11, day, h, m).getTime() / 1000;
const now = at(14);
const run = (over: Partial<AutomationRun>): AutomationRun => ({ id: 1, state: "done", at: at(9, 3), cause: "schedule", ...over });
const row = (over: Partial<AutomationRow> = {}): AutomationRow => ({ id: 1, name: "x", trigger: "Daily", project: "arakun", computer: "studio", on: true, by_hand: false, needs_pull: false, last: null, ...over });
const said = (m: unknown) => m as ServerMessage;

describe("what the computer sends", () => {
  it("is the list, each row with the run it speaks of", () => {
    const s = reduce(emptyLink(), said(wire.list));
    expect(s.automations!.list.map((a) => [a.name, a.project, a.on, a.by_hand, a.needs_pull, a.last?.state])).toEqual([
      ["Fix failing checks", "arakun", true, false, true, "waiting"],
      ["Morning brief", "arakun", true, false, false, "done"],
      ["Run the tests", null, true, true, false, undefined],
      ["Keep up with main", "storefront", false, false, false, "failed"],
      ["Merge when green", "storefront", true, false, false, undefined],
      ["Poll the queue", "storefront", true, false, false, undefined],
    ]);
    expect(s.automations!.list.map((a) => [a.needs_github, a.never, a.merges]).slice(3)).toEqual([
      [undefined, undefined, undefined],
      [true, undefined, 64],
      [undefined, "Every 5 minutes is the most often", undefined],
    ]);
    expect(lastLine(s.automations!.list[3])).toMatch(/^Off: it ran 6 times in an hour · Failed /);
    expect(s.automations!.cannot).toBeUndefined();
  });

  it("is the history of the one open, and of no other", () => {
    const open: AutomationHistory = { id: 7, runs: null };
    const s = reduce({ ...emptyLink(), automation: open }, said(wire.history));
    expect(s.automation!.runs!.map(runWord)).toEqual(["Waiting on you", "Done", "Failed", "Skipped", "Waiting for its turn", "Stopped", "Running"]);
    expect(s.automation!.runs!.map(runMark)).toEqual(["needsYou", undefined, "failed", undefined, undefined, undefined, "working"]);
    expect(reduce({ ...emptyLink(), automation: { id: 8, runs: null } }, said(wire.history)).automation!.runs).toBeNull();
    expect(reduce({ ...emptyLink(), automation: open }, said(wire.gone)).automation!.gone).toBe(true);
  });

  it("says when there can be none: a server, or an Arakun from before this", () => {
    expect(reduce(emptyLink(), said(wire.none_here)).automations).toEqual({ list: [], cannot: "server" });
    const refused = { type: "error", message: "bad message: unknown variant `automations`, expected one of `open`, `close` at line 1 column 21" };
    expect(reduce(emptyLink(), said(refused)).automations).toEqual({ list: [], cannot: "old" });
  });
});

describe("the words", () => {
  it("say how the last run went", () => {
    const line = (r: Partial<AutomationRun>, over: Partial<AutomationRow> = {}) => lastLine(row({ last: run(r), ...over }), now);
    expect(line({ ended: at(9, 5) })).toBe(`Done ${dayAndTime(at(9, 5), now)}`);
    expect(line({ state: "running", at: now - 260 })).toBe("Running for 4m");
    expect(line({ state: "waiting" })).toBe("Waiting on you");
    expect(line({ state: "queued" })).toBe("Waiting for its turn");
    // Stopped by a restart: no end is known.
    expect(line({ state: "stopped" })).toBe(`Stopped ${dayAndTime(at(9, 3), now)}`);
    expect(line({}, { on: false })).toMatch(/^Off · Done today /);
    expect(lastLine(row(), now)).toBe("Not run yet");
    expect(lastLine(row({ on: false }), now)).toBe("Off");
    // One that runs by hand has no switch, so it is never "off".
    expect(lastLine(row({ on: false, by_hand: true }), now)).toBe("Not run yet");
    // A state from a newer computer still says when.
    expect(line({ state: "paused" })).toMatch(/^Ran today /);
  });

  it("say what keeps one from starting, while it is on", () => {
    const github = { needs_github: true };
    expect(lastLine(row(github), now)).toBe("Needs GitHub");
    expect(lastLine(row({ ...github, last: run({ ended: at(9, 5) }) }), now)).toMatch(/^Needs GitHub · Done today /);
    // What goes now, or waits on you, comes first.
    expect(lastLine(row({ ...github, last: run({ state: "waiting" }) }), now)).toBe("Waiting on you");
    expect(lastLine(row({ ...github, on: false }), now)).toBe("Off");
    expect(blocked(row(github), "Studio")).toEqual({ title: "Needs GitHub", detail: "It waits for something on GitHub. Sign in to GitHub in Arakun on Studio." });
    const never = { never: "Every 5 minutes is the most often" };
    expect(blocked(row(never), "Studio")).toEqual({ title: "It never runs", detail: "Every 5 minutes is the most often. Change it in Arakun on Studio.", wrong: true });
    expect([row(), row({ ...github, on: false }), row({ ...never, on: false })].map((a) => blocked(a, "Studio"))).toEqual([null, null, null]);
  });

  it("say when, what started it and how long it took", () => {
    const start = at(13, 5);
    const when = dayAndTime(start, now);
    expect(runLine(run({ at: start, ended: start + 1140, cause: "event", event: "#428: checks failed" }), now)).toBe(`${when} · #428: checks failed · 19m`);
    expect(runLine(run({ at: start, state: "stopped" }), now)).toBe(`${when} · schedule`);
    expect(runLine(run({ at: start, ended: start, state: "skipped", cause: "by_hand" }), now)).toBe(`${when} · by hand`);
    expect(runLine(run({ at: now - 120, state: "running", cause: "command" }), now)).toMatch(/ · started by a session · 2m$/);
  });

  it("say the day in words when it is near", () => {
    expect(dayAndTime(at(9), now)).toMatch(/^today /);
    expect(dayAndTime(at(23, 59, 26), now)).toMatch(/^yesterday /);
    expect(dayAndTime(at(9, 0, 2), now)).not.toMatch(/day /);
    expect([42, 60, 1199, 3600, 3900].map(howLong)).toEqual(["42s", "1m", "19m", "1h", "1h 5m"]);
  });

  it("group a computer's rows by project, those without one last", () => {
    const rows = [row({ id: 1, project: null }), row({ id: 2, project: "b" }), row({ id: 3, project: "a" }), row({ id: 4, project: "b" })];
    expect(byProject(rows).map((g) => [g.project, g.rows.map((a) => a.id)])).toEqual([
      ["b", [2, 4]],
      ["a", [3]],
      [null, [1]],
    ]);
  });
});

describe("who watches", () => {
  const types = (link: ReturnType<typeof heldLink>) => link.sent.map((m) => (m as { type: string }).type);

  it("asks again when the link comes back, and says when the last screen leaves", () => {
    const link = heldLink({ connected: false });
    const off = watchAutomations(link);
    expect(types(link)).toEqual([]);
    link.set({ connected: true, automations: { list: [] } });
    link.emit({ type: "linked" });
    expect(types(link)).toEqual(["automations"]);
    off();
    expect(types(link)).toEqual(["automations", "automations_close"]);
  });

  it("leaves a history while the list still shows, so its notices come again", () => {
    const link = heldLink({ automations: { list: [] } });
    const list = watchAutomations(link);
    const history = watchAutomations(link, 7);
    history();
    expect(types(link)).toEqual(["automations", "automations", "automation", "automations_close", "automations"]);
    expect(link.getState().automation).toBeNull();
    list();
    expect(types(link).at(-1)).toBe("automations_close");
  });

  it("sends an older computer nothing it would refuse out loud", () => {
    const link = heldLink({ automations: { list: [], cannot: "old" } });
    watchAutomations(link)();
    expect(types(link)).toEqual(["automations"]);
  });
});
