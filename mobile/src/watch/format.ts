// What the phone tells a paired watch, and what the watch asks of it. The watch
// apps (targets/watch, wear/) only draw this: the protocol and the model stay
// here (docs/superpowers/specs/2026-12-16-watch-apps-design.md). Swift and
// Kotlin read the same fixtures in test/watch; change them together.

import type { SessionStatus } from "../lib/format";
import type { Entry, LinkState } from "../lib/model";
import { asksLine, needsYou } from "../lib/sessions";

/** The format's version. A side that gets another one asks for an update. */
export const WATCH_V = 1;

/** The most rows a snapshot carries. */
export const MAX_ROWS = 30;

export interface WatchRow {
  id: string;
  title: string;
  project?: string;
  status: SessionStatus;
  updated?: number;
  /** What a waiting session asks, as the phone's list says it. */
  asks?: string;
}

export interface WatchSnapshot {
  v: number;
  /** Unix seconds when the phone wrote it, so the watch can say how old it is. */
  at: number;
  /** The computer picked; null when the phone is signed out, which erases the watch. */
  computer: string | null;
  online: boolean;
  sessions: WatchRow[];
}

// What waits on you, then what runs, then the rest; the most recent first in each.
function rank(status: SessionStatus | undefined): number {
  if (status === "needs_input" || status === "error") return 0;
  return status === "working" ? 1 : 2;
}

/** What the watch shows of `state`, the link to `computer`, at unix second `at`. */
export function snapshot(state: LinkState | null, computer: string | null, at: number): WatchSnapshot {
  if (!state || computer === null) return { v: WATCH_V, at, computer: null, online: false, sessions: [] };
  const rows = state.inbox
    .slice()
    .sort((a, b) => rank(a.status) - rank(b.status) || (b.updated ?? 0) - (a.updated ?? 0))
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
      };
    });
  return { v: WATCH_V, at, computer, online: state.connected && state.pcOffline === null, sessions: rows };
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
 * `reply` takes words; `phone` is answered on the phone only (a secret, or
 * more than one question).
 */
export interface WatchAsk {
  kind: "permission" | "question" | "reply" | "phone";
  call?: string;
  text: string;
  options?: { id: string; label: string }[];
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
  options: { id: string; name: string }[];
}
interface Question {
  tool_call_id: string;
  questions: { question: string; options: string[]; multi?: boolean }[];
}

function ask(s: NonNullable<LinkState["session"]>): WatchAsk | undefined {
  const p = s.permission as Permission | null;
  if (p) return { kind: "permission", call: p.tool_call_id, text: `Run: ${p.title}`, options: p.options.map((o) => ({ id: o.id, label: o.name })) };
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
  | { do: "list" }
  | { do: "open" | "close" | "stop"; id: string }
  | { do: "send"; id: string; text: string }
  | { do: "answer"; id: string; call: string; option: string }
  | { do: "answer"; id: string; call: string; text: string }
);

export type WatchReply = { ok: true; rid?: string } | { ok: false; why: "offline" | "gone" | "taken" | "update" | "bad"; rid?: string };

const word = (v: unknown): v is string => typeof v === "string" && v.trim() !== "";

/** `json` as a command; "update" when it is another version's, null when it is none. */
export function readCommand(json: unknown): WatchCommand | "update" | null {
  if (!json || typeof json !== "object") return null;
  const c = json as Record<string, unknown>;
  if (typeof c.v !== "number" || typeof c.do !== "string") return null;
  if (c.v !== WATCH_V) return "update";
  if (c.rid !== undefined && typeof c.rid !== "string") return null;
  const rid = c.rid === undefined ? {} : { rid: c.rid };
  if (c.do === "list") return { v: WATCH_V, do: "list", ...rid };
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
      if (!word(c.call)) return null;
      if (word(c.option) && c.text === undefined) return { v: WATCH_V, do: "answer", id, call: c.call, option: c.option, ...rid };
      if (word(c.text) && c.option === undefined) return { v: WATCH_V, do: "answer", id, call: c.call, text: c.text, ...rid };
      return null;
    default:
      return null;
  }
}
