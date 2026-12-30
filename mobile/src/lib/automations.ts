// The automations of a computer as core/src/phone/automations.rs sends them,
// the words for their runs, and which phone screens watch them. What a step
// says, a prompt or a command, is never sent.
import type { Link } from "./link";
import type { LinkState } from "./model";
import { clock, fmtElapsed } from "./format";
import { refused } from "./supports";
import type { SessionState } from "../ui/Status";

export interface AutomationRun {
  id: number;
  state: "queued" | "running" | "waiting" | "done" | "failed" | "skipped" | "stopped" | string;
  /** When it started, or was skipped: unix seconds. */
  at: number;
  /** Missing while it goes, and for one a restart stopped. */
  ended?: number;
  cause: "schedule" | "by_hand" | "command" | "event" | string;
  /** What happened, for `event`: "#428: checks failed". */
  event?: string;
  /** Why it failed or was skipped. */
  why?: string;
  /** The session it started, while there is one to open. */
  session?: string;
}

export interface AutomationRow {
  id: number;
  name: string;
  /** The trigger as a sentence: "Weekdays at 09:00". */
  trigger: string;
  project: string | null;
  computer: string;
  on: boolean;
  /** Only a person starts it, so there is nothing to turn off. */
  by_hand: boolean;
  /** Run now has to be told which pull request, which is picked on the computer. */
  needs_pull: boolean;
  /** The run its row speaks of; `null` before the first. */
  last: AutomationRun | null;
  /** Turned off because it ran this often within an hour. */
  limit?: number;
  /** It is on and waits, as the computer can't read GitHub. */
  needs_github?: boolean;
  /** Why it never starts, though it is on: "Every 5 minutes is the most often". */
  never?: string;
  /** The pull request Run now merges, without waiting for its checks. */
  merges?: number;
}

export interface Automations {
  list: AutomationRow[];
  /** Why there is no list: an Arakun from before this, or a server from before it could run any. */
  cannot?: "old" | "server";
}

/** The history open on this phone; `runs` is null until the computer sends them. */
export interface AutomationHistory {
  id: number;
  runs: AutomationRun[] | null;
  /** The automation was removed. */
  gone?: boolean;
}

export type AutomationMessage =
  | { type: "automations"; list: AutomationRow[]; unsupported?: boolean }
  | { type: "automation"; id: number; runs: AutomationRun[]; gone?: boolean }
  | { type: "automation_ran"; id: number; run?: AutomationRun; gone?: boolean; error?: string };

/** Where the History of automation `id` is, on the computer with this label. */
export function automationRoute(id: number | string, on?: string) {
  return { pathname: "/automations/[id]" as const, params: on ? { id: String(id), on } : { id: String(id) } };
}

/** An Arakun from before automations on the phone refuses each of their messages. */
export const refusedAutomations = (msg: Parameters<typeof refused>[0]) => refused(msg)?.startsWith("automation") ?? false;

/** The state after this phone sends `msg`: a history opened, a switch that turns at once. */
export function sentAutomation(s: LinkState, msg: { type: string; [k: string]: unknown }): LinkState {
  if (msg.type === "automation" && typeof msg.id === "number") {
    return s.automation?.id === msg.id && !s.automation.gone ? s : { ...s, automation: { id: msg.id, runs: null } };
  }
  if (msg.type === "automations_close") return s.automation ? { ...s, automation: null } : s;
  if (msg.type === "automation_on" && s.automations) {
    // The computer sends its list either way, so a switch it did not turn goes back.
    const list = s.automations.list.map((a) => (a.id === msg.id ? { ...a, on: msg.on === true } : a));
    return { ...s, automations: { ...s.automations, list } };
  }
  return s;
}

// ---- which screens watch ----

const watchers = new WeakMap<Link, { list: number }>();

/**
 * Asks `link` for its automations, and for the history of `id` with one, and
 * again each time it connects. Gives back what stops it. The computer holds
 * its notices back for a history on screen, so leaving one says so at once,
 * also with the list still showing.
 */
export function watchAutomations(link: Link, id?: number): () => void {
  const w = watchers.get(link) ?? { list: 0 };
  watchers.set(link, w);
  w.list++;
  const ask = () => {
    if (!link.getState().connected) return;
    link.send({ type: "automations" });
    if (id !== undefined) link.send({ type: "automation", id });
  };
  ask();
  const off = link.subscribeEvents((e) => {
    if (e.type === "linked") ask();
  });
  return () => {
    off();
    w.list--;
    if (w.list && id === undefined) return;
    // An older computer would answer this with an error.
    const known = link.getState().automations;
    if (!link.getState().connected || !known || known.cannot === "old") return;
    link.send({ type: "automations_close" });
    if (w.list) link.send({ type: "automations" });
  };
}

// ---- words ----

const WORDS: Record<string, string> = {
  queued: "Waiting for its turn",
  running: "Running",
  waiting: "Waiting on you",
  done: "Done",
  failed: "Failed",
  skipped: "Skipped",
  stopped: "Stopped",
};

export function runWord(run: AutomationRun): string {
  return WORDS[run.state] ?? "Ran";
}

/** The mark next to the word; none for a run with nothing left to look at. */
export function runMark(run: AutomationRun): SessionState | undefined {
  if (run.state === "waiting") return "needsYou";
  if (run.state === "running") return "working";
  return run.state === "failed" ? "failed" : undefined;
}

/** "today 09:03", "yesterday 09:03", "2 Jan 09:11". */
export function dayAndTime(unix: number, now: number = Date.now() / 1000): string {
  const at = new Date(unix * 1000);
  const days = (d: Date) => Math.round(new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime() / 86_400_000);
  const before = days(new Date(now * 1000)) - days(at);
  const day = before === 0 ? "today" : before === 1 ? "yesterday" : at.toLocaleDateString([], { day: "numeric", month: "short" });
  return `${day} ${clock(unix)}`;
}

/** "19m", "1h 5m"; whole minutes from a minute up. */
export function howLong(secs: number): string {
  if (secs < 60) return fmtElapsed(secs * 1000);
  const mins = Math.floor(secs / 60);
  if (mins < 60) return `${mins}m`;
  return mins % 60 ? `${Math.floor(mins / 60)}h ${mins % 60}m` : `${mins / 60}h`;
}

const GOES = ["waiting", "running", "queued"];

/**
 * The last line of a row: how its run went, after "Off" when its switch is
 * off, or "Needs GitHub" while it waits for that and no run goes.
 */
export function lastLine(a: AutomationRow, now: number = Date.now() / 1000): string {
  const off = !a.on && !a.by_hand;
  const github = !!a.needs_github && a.on && !GOES.includes(a.last?.state ?? "");
  const why = off && a.limit ? `Off: it ran ${a.limit} times in an hour` : off ? "Off" : github ? "Needs GitHub" : "";
  return [why, a.last ? lastRun(a.last, now) : why ? "" : "Not run yet"].filter(Boolean).join(" · ");
}

/** What keeps one that is on from starting, for its page; null when nothing does. `computer` is where to change it. */
export function blocked(a: AutomationRow, computer: string): { title: string; detail: string; wrong?: boolean } | null {
  if (!a.on) return null;
  if (a.never) return { title: "It never runs", detail: `${a.never}. Change it in Arakun on ${computer}.`, wrong: true };
  if (a.needs_github) return { title: "Needs GitHub", detail: `It waits for something on GitHub. Sign in to GitHub in Arakun on ${computer}.` };
  return null;
}

function lastRun(run: AutomationRun, now: number): string {
  const word = runWord(run);
  if (run.state === "waiting" || run.state === "queued") return word;
  if (run.state === "running") return `${word} for ${howLong(Math.max(1, now - run.at))}`;
  return `${word} ${dayAndTime(run.ended ?? run.at, now)}`;
}

const CAUSES: Record<string, string> = { schedule: "schedule", by_hand: "by hand", command: "started by a session" };

/** The line under a run in the History: when, what started it, how long it took. */
export function runLine(run: AutomationRun, now: number = Date.now() / 1000): string {
  const cause = run.event ?? CAUSES[run.cause] ?? "";
  const took = run.state === "running" || run.state === "waiting" ? now - run.at : run.ended && run.state !== "skipped" ? run.ended - run.at : 0;
  return [dayAndTime(run.at, now), cause, took > 0 ? howLong(took) : ""].filter(Boolean).join(" · ");
}

/** The rows of one computer by project, in the order they come; those without one last. */
export function byProject(list: AutomationRow[]): { project: string | null; rows: AutomationRow[] }[] {
  const groups = new Map<string | null, AutomationRow[]>();
  for (const a of list) groups.set(a.project, [...(groups.get(a.project) ?? []), a]);
  return [...groups].map(([project, rows]) => ({ project, rows })).sort((a, b) => Number(a.project === null) - Number(b.project === null));
}

/** What a session's agent asks to do with an automation: the card as the computer sends it (`approval` in core/src/phone/automations.rs). */
export interface AutomationAsked {
  /** "Claude Code wants to add an automation" */
  title: string;
  name: string;
  /** WHEN, DO and THEN, each with what it says. */
  lines: { word: string; text: string }[];
  /** Where it runs, with what permissions, how often. */
  facts: { label: string; value: string }[];
  note: string | null;
}

/** The request in one line, for a folded card, a screen reader and the watch. */
export const askedLine = (a: AutomationAsked) => `${a.title}: ${a.name}`;
