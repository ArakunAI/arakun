// What the phone tells a paired watch, and what the watch asks of it. The watch
// apps (targets/watch, wear/) only draw this: the protocol and the model stay
// here (docs/superpowers/specs/2026-12-16-watch-apps-design.md). Swift and
// Kotlin read the same fixtures in test/watch; change them together.

import { askedLine, type AutomationAsked } from "../lib/automations";
import type { SessionStatus } from "../lib/format";
import type { Entry, LinkState, Place } from "../lib/model";
import { asksLine, listed, needsYou } from "../lib/sessions";

/** The format's version. A side that gets another one asks for an update. */
export const WATCH_V = 1;

/** The most rows a snapshot carries. */
export const MAX_ROWS = 30;
/** The most places and computers it carries: what a watch can list. */
export const MAX_CHOICES = 12;

export interface WatchRow {
  id: string;
  title: string;
  project?: string;
  status: SessionStatus;
  updated?: number;
  /** What a waiting session asks, as the phone's list says it. */
  asks?: string;
  /** The permission it waits on, which the list can allow or deny without opening it. */
  call?: string;
}

/** Where a session can start. */
export interface WatchPlace {
  /** What `start` names as `env`. */
  path: string;
  project: string;
  /** The environment's name, when it is not the project's. */
  env?: string;
}

/** One of the account's computers. */
export interface WatchComputer {
  /** What `pick` names. */
  label: string;
  name: string;
  online: boolean;
}

/** What only the watch app reads of a snapshot; the widgets get none of it. */
export interface WatchExtras {
  /** The picked computer's label. */
  label?: string;
  /** The account's computers, once the watch asked for them. */
  computers?: WatchComputer[];
}

export interface WatchSnapshot {
  v: number;
  /** Unix seconds when the phone wrote it, so the watch can say how old it is. */
  at: number;
  /** The computer picked; null when the phone is signed out, which erases the watch. */
  computer: string | null;
  online: boolean;
  sessions: WatchRow[];
  label?: string;
  /** Absent from a computer that names none: the watch then offers no new session. */
  places?: WatchPlace[];
  computers?: WatchComputer[];
}

// What waits on you, then what runs, then the rest; the most recent first in each.
function rank(status: SessionStatus | undefined): number {
  if (status === "needs_input" || status === "error") return 0;
  return status === "working" ? 1 : 2;
}

// The environment only where it says more than the project, as the phone's list does (placeLabel).
function place(p: Place): WatchPlace {
  return { path: p.path, project: p.project, ...(p.env && p.env !== p.project ? { env: p.env } : {}) };
}

/** The list's order, which a row changed by a notice is put back in (src/widgets/patch.ts). */
export function byRank(a: { status?: SessionStatus; updated?: number }, b: { status?: SessionStatus; updated?: number }): number {
  return rank(a.status) - rank(b.status) || (b.updated ?? 0) - (a.updated ?? 0);
}

/** What the watch shows of `state`, the link to `computer`, at unix second `at`. */
export function snapshot(state: LinkState | null, computer: string | null, at: number, extras: WatchExtras = {}): WatchSnapshot {
  const list = widgetSnapshot(state, computer, at);
  if (!state || list.computer === null) return list;
  const places = state.places.slice(0, MAX_CHOICES).map(place);
  return {
    ...list,
    ...(extras.label ? { label: extras.label } : {}),
    ...(places.length ? { places } : {}),
    ...(extras.computers ? { computers: extras.computers.slice(0, MAX_CHOICES) } : {}),
  };
}

/** The list alone, which the phone's own widgets draw (src/widgets): no places, no computers. */
export function widgetSnapshot(state: LinkState | null, computer: string | null, at: number): WatchSnapshot {
  if (!state || computer === null) return { v: WATCH_V, at, computer: null, online: false, sessions: [] };
  // An archived session is in no list of the phone, so in none here.
  const rows = listed(state.inbox)
    .slice()
    .sort(byRank)
    .slice(0, MAX_ROWS)
    .map((s): WatchRow => {
      const status = s.status ?? "idle";
      const asks = needsYou({ status }) ? asksLine({ status, asks: s.asks }) : "";
      return {
        id: s.id,
        title: s.title || "Untitled session",
        ...(s.project ? { project: s.project } : {}),
        status,
        ...(s.updated !== undefined ? { updated: s.updated } : {}),
        ...(asks ? { asks } : {}),
        ...(s.asks?.kind === "permission" && s.asks.call ? { call: s.asks.call } : {}),
      };
    });
  return { v: WATCH_V, at, computer, online: state.connected && state.pcOffline === null, sessions: rows };
}

/**
 * What a widget shows of a snapshot: the counts, the first session that waits
 * and what it asks. The watch's widgets are woken for a change in this, not
 * for a list that only got newer (the system allows 50 wakes a day).
 */
export function widgetKey(s: WatchSnapshot): string {
  const waits = s.sessions.filter((r) => needsYou(r));
  const working = s.sessions.filter((r) => r.status === "working").length;
  const first = waits[0];
  return JSON.stringify([waits.length, working, first?.id ?? "", first?.asks ?? "", s.computer ?? ""]);
}

/** The most entries a session carries, and the longest an entry's text may be. */
export const MAX_ENTRIES = 30;
export const MAX_TEXT = 2000;

export type WatchEntryKind = "user" | "agent" | "tool" | "thought" | "notice";

export interface WatchEntry {
  /** Its number in the session. */
  n: number;
  kind: WatchEntryKind;
  text: string;
}

/**
 * What the session waits on. `permission` and `question` have buttons;
 * `reply` takes words; `phone` is answered on the phone only (a secret, an
 * automation, or more than one question).
 */
export interface WatchAsk {
  kind: "permission" | "question" | "reply" | "phone";
  call?: string;
  text: string;
  options?: WatchOption[];
}

export interface WatchOption {
  id: string;
  label: string;
  /** A permission's option lets the tool call go ahead or not; a question's has none. */
  kind?: "allow" | "deny";
}

export interface WatchSession {
  v: number;
  id: string;
  title: string;
  status: SessionStatus;
  entries: WatchEntry[];
  ask?: WatchAsk;
  /** Prompts waiting for the turn to end. */
  queue: number;
}

const str = (v: unknown) => (typeof v === "string" ? v : "");

/** Markdown as the words a watch shows: no marks, links as their words, no pictures. */
export function plainText(md: string): string {
  return md
    .replace(/^```.*$/gm, "")
    .replace(/!\[[^\]]*\]\([^)]*\)/g, "")
    .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/^#{1,6}\s+/gm, "")
    .replace(/^\s*>\s?/gm, "")
    .replace(/(\*\*|__|\*|_|`|~~)(\S(?:.*?\S)?)\1/g, "$2")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

function cut(text: string): string {
  return text.length > MAX_TEXT ? `${text.slice(0, MAX_TEXT - 1)}…` : text;
}

function entry(e: Entry, n: number): WatchEntry | null {
  switch (e.type) {
    case "user":
    case "agent":
      return { n, kind: e.type, text: cut(plainText(str(e.text))) };
    case "tool": {
      const command = str(e.command);
      return { n, kind: "tool", text: cut(command ? `Ran ${command}` : str(e.title)) };
    }
    case "thought":
      return { n, kind: "thought", text: "Thinking" };
    case "notice":
      return { n, kind: "notice", text: cut(str(e.text)) };
    default:
      return null;
  }
}

interface Permission {
  tool_call_id: string;
  title: string;
  options: { id: string; name: string; kind?: string }[];
  automation?: AutomationAsked | null;
}
interface Question {
  tool_call_id: string;
  questions: { question: string; options: string[]; multi?: boolean }[];
}

// `allow_once` and `allow_always` allow; `reject_once` and `reject_always` deny.
function option(o: Permission["options"][number]): WatchOption {
  const kind = o.kind?.startsWith("allow") ? "allow" : o.kind?.startsWith("reject") ? "deny" : undefined;
  return { id: o.id, label: o.name, ...(kind ? { kind } : {}) };
}

function ask(s: NonNullable<LinkState["session"]>): WatchAsk | undefined {
  const p = s.permission as Permission | null;
  // Its prompt stays on the phone, which has the room to show what is allowed.
  if (p?.automation) return { kind: "phone", call: p.tool_call_id, text: askedLine(p.automation) };
  if (p) return { kind: "permission", call: p.tool_call_id, text: `Run: ${p.title}`, options: p.options.map(option) };
  const q = s.question as Question | null;
  if (q) {
    const [one, ...more] = q.questions;
    if (!one || more.length || one.multi) return { kind: "phone", call: q.tool_call_id, text: one?.question ?? "" };
    if (!one.options.length) return { kind: "reply", call: q.tool_call_id, text: one.question };
    return { kind: "question", call: q.tool_call_id, text: one.question, options: one.options.map((o) => ({ id: o, label: o })) };
  }
  // A secret's values never leave for the watch: its name only.
  const secret = s.secret as { label?: string } | null | undefined;
  if (secret) return { kind: "phone", text: `Asks for: ${secret.label ?? ""}` };
  return undefined;
}

/** What the watch shows of the session open on `state`'s link; null before one is open. */
export function watchSession(state: LinkState): WatchSession | null {
  const s = state.session;
  if (!s) return null;
  const entries: WatchEntry[] = [];
  s.entries.forEach((e, i) => {
    const w = entry(e, s.from + i);
    if (w) entries.push(w);
  });
  const a = ask(s);
  return {
    v: WATCH_V,
    id: s.id,
    title: s.title || "Untitled session",
    status: s.status,
    entries: entries.slice(-MAX_ENTRIES),
    ...(a ? { ask: a } : {}),
    queue: s.queue?.length ?? 0,
  };
}

/** What the watch asks; `rid` names it on Android, where the reply is a message of its own. */
export type WatchCommand = { v: number; rid?: string } & (
  | { do: "list" | "computers" }
  | { do: "open" | "close" | "stop"; id: string }
  | { do: "send"; id: string; text: string }
  | { do: "answer"; id: string; call: string; option: string }
  | { do: "answer"; id: string; call: string; text: string }
  /** From the list, where the watch has no options: the permission's allow-once or reject-once one. */
  | { do: "answer"; id: string; call: string; choice: "allow" | "deny" }
  /** A new session in the place at `env`, with `text` as its first prompt. */
  | { do: "start"; env: string; text: string }
  | { do: "pick"; label: string }
);

/** `id` is the session a `start` made. */
export type WatchReply = { ok: true; rid?: string; id?: string } | { ok: false; why: "offline" | "gone" | "taken" | "update" | "bad"; rid?: string };

const word = (v: unknown): v is string => typeof v === "string" && v.trim() !== "";

/** `json` as a command; "update" when it is another version's, null when it is none. */
export function readCommand(json: unknown): WatchCommand | "update" | null {
  if (!json || typeof json !== "object") return null;
  const c = json as Record<string, unknown>;
  if (typeof c.v !== "number" || typeof c.do !== "string") return null;
  if (c.v !== WATCH_V) return "update";
  if (c.rid !== undefined && typeof c.rid !== "string") return null;
  const rid = c.rid === undefined ? {} : { rid: c.rid };
  if (c.do === "list" || c.do === "computers") return { v: WATCH_V, do: c.do, ...rid };
  if (c.do === "start") return word(c.env) && word(c.text) ? { v: WATCH_V, do: "start", env: c.env, text: c.text, ...rid } : null;
  if (c.do === "pick") return word(c.label) ? { v: WATCH_V, do: "pick", label: c.label, ...rid } : null;
  if (!word(c.id)) return null;
  const id = c.id;
  switch (c.do) {
    case "open":
    case "close":
    case "stop":
      return { v: WATCH_V, do: c.do, id, ...rid };
    case "send":
      return word(c.text) ? { v: WATCH_V, do: "send", id, text: c.text, ...rid } : null;
    case "answer":
      // Exactly one of an option, words or a choice.
      if (!word(c.call) || [c.option, c.text, c.choice].filter((x) => x !== undefined).length !== 1) return null;
      if (word(c.option)) return { v: WATCH_V, do: "answer", id, call: c.call, option: c.option, ...rid };
      if (word(c.text)) return { v: WATCH_V, do: "answer", id, call: c.call, text: c.text, ...rid };
      if (c.choice === "allow" || c.choice === "deny") return { v: WATCH_V, do: "answer", id, call: c.call, choice: c.choice, ...rid };
      return null;
    default:
      return null;
  }
}
