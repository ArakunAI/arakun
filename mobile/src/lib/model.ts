// What the computer has told this phone, and how each message changes it.
// The screen's own state (what is typed, which sheet is open) lives in React;
// this is only what came over the link.

import { type AutomationHistory, type AutomationMessage, type AutomationRun, type Automations, refusedAutomations } from "./automations";
import type { SessionStatus } from "./format";
import { refused } from "./supports";

export type Entry = Record<string, unknown>;

/** A row of the inbox, as the computer sends it. */
export interface InboxSession {
  id: string;
  title?: string;
  agent?: string;
  status?: SessionStatus;
  project?: string;
  env?: string;
  /** The folder it runs in, which `list_files` names. */
  place?: string;
  /** Unix time of the last change. */
  updated?: number;
  added?: number;
  removed?: number;
  /** What a waiting session asks, so the inbox alone says it. An `automation` is allowed only in its session, which shows all of it. `call` is the request's tool call id (missing from an older computer). */
  asks?: { kind: string; text: string; call?: string };
  /** Its pull request, when it has one. */
  pr?: string | null;
  /** Archived on the computer: left out of the lists. Missing from an older computer. */
  settled?: boolean;
  /** The session whose agent started it: a worker's captain, or the worker that started it. Only a session an agent started has one. */
  opener?: string;
  /** It was told to lead a swarm. */
  captain?: boolean;
  [k: string]: unknown;
}

/** Where a session can start. */
export interface Place {
  path: string;
  project: string;
  env?: string;
  branch?: string;
  agent?: string;
  /** Whether its agents run sandboxed (`place_sandbox` changes it). The page
   * shows no switch for it: Settings in the app does. */
  sandbox?: boolean;
  [k: string]: unknown;
}

/** The session open on this phone. `entries` holds the ones from `from` on. */
export interface Session {
  id: string;
  title: string;
  agent: string;
  status: SessionStatus;
  count: number;
  from: number;
  entries: Entry[];
  permission: unknown;
  question: unknown;
  /** The secret card it shows (`request_secret`), and whether this connection may carry the answer. */
  secret?: unknown;
  place: string;
  usage?: unknown;
  elapsed_ms?: number | null;
  /** When `elapsed_ms` was heard, so the clock can run on from it. */
  elapsedAt?: number;
  changes?: unknown;
  /** Prompts the computer holds until the turn ends, and whether a Stop paused them. */
  queue?: string[];
  queue_paused?: boolean;
  /** The computer has sent the session since it was opened here. */
  loaded?: boolean;
  /** The computer does not know the session, such as one deleted since a notice came. */
  gone?: boolean;
  [k: string]: unknown;
}

/** This phone as the computer keeps it, from `/me`. */
export interface Me {
  id?: string;
  name?: string;
  host?: string;
  push_key?: string;
  notifying?: boolean;
  /** Whether it updates this phone's Live Activity; missing from an older computer, which can't. */
  live?: boolean;
  /** The two numbers and `muted` are missing from an older computer: use the defaults. */
  notices?: { done: boolean; input: boolean; error: boolean; away_after_secs?: number; min_turn_secs?: number };
  /** Ids of the sessions whose notices are off. */
  muted?: string[];
  [k: string]: unknown;
}

export type Setting = Record<string, unknown>;

/** A subagent of the open session, as the computer lists it (`brief`, no transcript). */
export interface Subagent {
  id: string;
  name: string;
  task: string;
  /** running, completed, failed or cancelled. */
  state: string;
  /** Unix seconds. */
  started: number;
  /** Null while it runs. */
  ended?: number | null;
  /** The tool call in the session that started it: its row there. */
  call?: string | null;
  /** The subagent that started it, when another one did. */
  host?: string | null;
  /** What it waits on you for, while it does. An older computer never sends it. */
  asks?: string | null;
  /** The ids it had before a resume gave it a new one. Left out without any, and by an older computer. */
  earlier?: string[];
}

/** The transcript of the subagent open on this phone: entries `from..from+entries.length` of `count`. */
export interface SubagentTranscript {
  id: string;
  /** The computer has sent some of it. */
  loaded: boolean;
  count: number;
  from: number;
  entries: Entry[];
}

export type ServerMessage =
  | { type: "pong" }
  | { type: "inbox"; host: string; sessions: InboxSession[]; places?: Place[]; watch_several?: boolean }
  | { type: "usage"; agents: unknown[] }
  | ({ type: "session"; id: string; from: number; count: number; entries: Entry[] } & Partial<Omit<Session, "id" | "from" | "count" | "entries">>)
  | { type: "entries"; id: string; from: number; count: number; entries: Entry[]; older?: boolean }
  /** Only the words of entry `n` changed: their first `at` UTF-16 units stay, then `text`. */
  | { type: "append"; id: string; n: number; at: number; text: string }
  | { type: "commands"; id: string; commands: unknown[] }
  /** The files of folder `place` that `@` completes; `more` when the list was cut. */
  | { type: "files"; place: string; files: string[]; more?: boolean }
  | { type: "subagents"; id: string; subagents: Subagent[]; brief?: boolean }
  | { type: "subagent_entries"; id: string; subagent: string; from: number; count: number; entries: Entry[]; older?: boolean }
  | ({ type: "state"; id: string } & Partial<Omit<Session, "id" | "from" | "count" | "entries">>)
  | { type: "changes"; id: string; turns: unknown[] }
  | { type: "diff"; id: string; entry: number; index: number; [k: string]: unknown }
  | { type: "settings"; id: string; settings: Setting[] }
  /** `agents`: those a session can start on there; a computer from before it said sends none. */
  | { type: "options"; env: string; agent: string; settings: Setting[]; agents?: string[] }
  | { type: "started"; id: string }
  /** Whether an answer from a notice reached request `tool_call_id` of session `id`. */
  | { type: "answered"; id: string; tool_call_id: string; ok: boolean }
  /** The prompt this phone sent as `sent` did not reach session `id`. */
  | { type: "unsent"; id: string; sent: string; message: string }
  /** Page `name` of folder `place`'s artifacts/ as one file, or why not. */
  | { type: "artifact_page"; place: string; name: string; id?: number; title?: string; html?: string; error?: string }
  /** The answer to git call `ref`: what it gave, or why not. */
  | { type: "git"; ref: number; ok?: unknown; error?: string; timed_out?: boolean }
  | AutomationMessage
  /**
   * `id` is the session it is about, when the computer says. `unknown` is the
   * request it is too old to know, and `seq` that request's number: read them
   * with `refused`.
   */
  | { type: "error"; message: string; id?: string; unknown?: string; seq?: number };

/** An artifact page asked for: loading until `html` or `error` comes. */
export interface ArtifactPage {
  place: string;
  name: string;
  /** The ask's number, which its answer carries back. */
  id: number;
  title?: string;
  html?: string;
  error?: string;
}

/** One entry of an environment's history, as the computer keeps it (`arakun vcs log --json`). */
export interface HistoryEntry {
  n: number;
  /** Unix seconds. */
  at: number;
  kind: "turn" | "git" | "edit" | "restore" | "undo" | "sync" | "land" | "named" | string;
  session?: string;
  turn?: number;
  agent?: string;
  model?: string;
  before?: { head?: string; branch?: string };
  after?: { head?: string; branch?: string };
  commits?: string[];
  files?: number;
  name?: string;
  undoes?: number;
}

/** A page of the history, newest first. `off`: checkpoints are turned off on the computer. */
export interface HistoryPage {
  entries: HistoryEntry[];
  turns_open: number;
  off: boolean;
}

/** How an undo ended. `refused` is why nothing was put back, as the computer names it. */
export interface PutBack {
  refused?: string | Record<string, unknown> | null;
  entry?: number | null;
  files: number;
  skipped: number;
  head?: string | null;
  pushed: boolean;
}

/** The history of the open session's folder: asked for as git call `ask`, and the undo asked for last. */
export interface History {
  place: string;
  ask: number;
  page?: HistoryPage;
  error?: string;
  undo?: { ask: number; n: number; done?: PutBack; error?: string };
}

/** Said when the computer does not answer for its history yet. */
export const HISTORY_TOO_OLD = "Update Arakun on the computer to see the history here.";

/** Said when the computer does not know `artifact_page` yet. */
export const ARTIFACT_TOO_OLD = "Update Arakun on the computer to open artifacts here.";

export type UsageMessage = Extract<ServerMessage, { type: "usage" }>;
export type DiffMessage = Extract<ServerMessage, { type: "diff" }>;
export type OptionsMessage = Extract<ServerMessage, { type: "options" }>;

/** What this page sends the computer. Only `type` is checked here. */
export type ClientMessage = { type: string; [k: string]: unknown };

export interface LinkState {
  connected: boolean;
  host: string;
  inbox: InboxSession[];
  places: Place[];
  /** Whether the computer archives and restores a session when this device asks (`archive_sessions`). */
  archives: boolean;
  session: Session | null;
  /** Both agents' plan limits. */
  usage: UsageMessage | null;
  /** The computer's VAPID public key, which this phone subscribes with. */
  pushKey: string;
  me: Me | null;
  /** Through the relay: since when (unix) the computer has been away, while it is. */
  pcOffline: number | null;
  /** A cloud environment asked to wake for a task, until it is back. */
  waking: boolean;
  /** Why the service would not wake it, until it is back; "" when it did not refuse. */
  wakeRefused: string;
  // The rest belongs to the open session and goes when it closes.
  commands: unknown[];
  /** The files `@` completes in the open session's folder, once asked for. */
  files: { place: string; files: string[]; more: boolean } | null;
  /** The artifact page open over the session, once asked for. */
  artifact: ArtifactPage | null;
  subagents: Subagent[];
  /** The subagent whose transcript is open, kept live by the computer. */
  subagent: SubagentTranscript | null;
  /** The turns of the list of changes, once asked for. */
  changes: unknown[] | null;
  /** Diffs asked for, by `${entry}:${index}`. */
  diffs: Record<string, DiffMessage>;
  /** The history of the open session's folder, once asked for. */
  history: History | null;
  settings: Setting[] | null;
  /** The last answer about a New session form's choices; the form checks env and agent. */
  options: OptionsMessage | null;
  /** The computer's automations, once asked for; the last ones heard while it is away. */
  automations: Automations | null;
  /** The automation whose history is open. */
  automation: AutomationHistory | null;
}

/**
 * What the link tells the screen besides the state: things to show once,
 * or that the screen must act on.
 * - `toast`: a short line to show.
 * - `session-elsewhere`: the session a notification opened is not on this
 *   computer; the link has closed it, the screen goes back to the inbox.
 * - `started`: a session the New session form asked for began and is open.
 * - `error`: the computer refused something, such as a start.
 * - `unsent`: a prompt this phone sent (`sent`, its id) did not reach `session`.
 * - `linked`: the computer answered; the screen sends what it needs again.
 * - `answered`: whether an answer sent from a notice reached its request.
 * - `ran`: how Run now on an automation went.
 * - `unpaired`: no token, or the computer refused it; `message` says why ("" for none).
 * - `closed`: the relay ended the link for good (`signed_out`, `refused`,
 *   `untrusted`); `detail` is its reason.
 */
export type LinkEvent =
  | { type: "toast"; text: string }
  | { type: "session-elsewhere"; id: string }
  | { type: "started"; id: string }
  | { type: "error"; message: string }
  | { type: "unsent"; session: string; sent: string; message: string }
  | { type: "linked" }
  | { type: "wake-refused"; message: string }
  | { type: "answered"; id: string; tool_call_id: string; ok: boolean }
  | { type: "ran"; id: number; run?: AutomationRun; gone?: boolean; error?: string }
  | { type: "unpaired"; message: string }
  | { type: "closed"; kind: string; detail: string };

export function emptyLink(): LinkState {
  return {
    connected: false,
    host: "",
    inbox: [],
    places: [],
    archives: false,
    session: null,
    usage: null,
    pushKey: "",
    me: null,
    pcOffline: null,
    waking: false,
    wakeRefused: "",
    options: null,
    automations: null,
    automation: null,
    ...sessionParts(),
  };
}

function sessionParts() {
  return { commands: [], files: null, artifact: null, subagents: [] as Subagent[], subagent: null, changes: null, diffs: {}, history: null, settings: null };
}

/** The history of folder `place` asked for as git call `ask`. What was read before stays on screen until the answer comes. */
export function askHistory(s: LinkState, place: string, ask: number): LinkState {
  const old = s.history?.place === place ? s.history : null;
  return { ...s, history: { place, ask, page: old?.page, undo: old?.undo } };
}

/** Entry `n` of the history on screen asked to be taken back, as git call `ask`. */
export function askUndo(s: LinkState, n: number, ask: number): LinkState {
  return s.history ? { ...s, history: { ...s.history, undo: { ask, n } } } : s;
}

/** Page `name` of folder `place`'s artifacts/ asked for as ask `id`: loading until the computer sends it. */
export function askArtifact(s: LinkState, place: string, name: string, id: number): LinkState {
  return { ...s, artifact: { place, name, id } };
}

/** Subagent `id`'s transcript opened (null: closed), empty until the computer sends it. */
export function watchSubagent(s: LinkState, id: string | null): LinkState {
  if (!id) return s.subagent ? { ...s, subagent: null } : s;
  if (s.subagent?.id === id) return s;
  return { ...s, subagent: { id, loaded: false, count: 0, from: 0, entries: [] } };
}

/**
 * A subagent's entries after `subagent_entries`: from its `from` on changed,
 * or older ones (`older`) put in front of what is loaded.
 */
function page(from: number, entries: Entry[], msg: { from: number; entries: Entry[]; older?: boolean }): { from: number; entries: Entry[] } {
  if (msg.older) return { from: msg.from, entries: msg.entries.slice(0, Math.max(0, from - msg.from)).concat(entries) };
  // Nothing loaded yet: the first tail says where it starts.
  if (msg.from <= from || entries.length === 0) return { from: msg.from, entries: msg.entries };
  return { from, entries: entries.slice(0, msg.from - from).concat(msg.entries) };
}

/** Whether `id` names subagent `a`, now or before a resume. */
export function answersTo(a: Subagent, id: string): boolean {
  return a.id === id || !!a.earlier?.includes(id);
}

/** The subagent that tool entry `e` started, if the computer listed one for it. */
export function subagentOf(e: Entry, subagents: Subagent[]): Subagent | undefined {
  if (e.type !== "tool" || typeof e.id !== "string") return undefined;
  const id = e.id;
  // AIR leaves the Agent call out and stands in for it with `subagent:<child>`.
  const child = id.startsWith("subagent:") ? id.slice("subagent:".length) : id;
  return subagents.find((a) => a.call === id || answersTo(a, child));
}

/** The session `id` opened, filled from its inbox row until the computer answers. */
export function openSession(s: LinkState, id: string): LinkState {
  const row = s.inbox.find((r) => r.id === id);
  const session: Session = {
    id,
    title: row?.title ?? "",
    agent: row?.agent ?? "",
    status: row?.status ?? "idle",
    count: 0,
    from: 0,
    entries: [],
    permission: null,
    question: null,
    place: row?.project ?? "",
  };
  return { ...s, ...sessionParts(), session };
}

export function closeSession(s: LinkState): LinkState {
  return { ...s, ...sessionParts(), session: null };
}

/** What `/me` says about this phone, kept. */
export function tookMe(s: LinkState, me: Me): LinkState {
  return { ...s, host: me.host || s.host, pushKey: me.push_key || "", me };
}

// What a computer says to an open of a session it does not have. The app
// says it with no id, so the words are all there is to go by.
export const SESSION_GONE = "that session is gone";

/** Whether `msg` refuses the session open here, before it came. */
export function refusedOpen(s: LinkState, msg: { message: string; id?: string }): s is LinkState & { session: Session } {
  if (!s.session || s.session.loaded) return false;
  return msg.id ? msg.id === s.session.id : msg.message === SESSION_GONE;
}

/** Whether `msg` is about the session open here. */
function forOpen(s: LinkState, msg: { id: string }): s is LinkState & { session: Session } {
  return !!s.session && s.session.id === msg.id;
}

/** The state after `msg`; `s` itself is left as it was. `now` stamps `elapsedAt`. */
export function reduce(s: LinkState, msg: ServerMessage, now: number = Date.now()): LinkState {
  switch (msg.type) {
    case "inbox":
      // Only a server says `watch_several`, and only a server archives for a device: the app on a computer answers that it is done there.
      return { ...s, host: msg.host, inbox: msg.sessions, places: msg.places || [], archives: msg.watch_several === true };
    case "usage":
      return { ...s, usage: msg };
    case "session": {
      if (!forOpen(s, msg)) return s;
      const { type: _, ...fields } = msg;
      const before = s.session.entries;
      const from = s.session.from;
      // Opened again after a reconnect: the computer sends its last entries,
      // which overlap what is loaded here (older ones included).
      const overlaps = before.length > 0 && msg.from >= from && msg.from <= from + before.length;
      const session: Session = { ...s.session, ...fields, elapsedAt: now, loaded: true };
      if (overlaps) {
        session.from = from;
        session.entries = before.slice(0, msg.from - from).concat(msg.entries);
      }
      return { ...s, session };
    }
    case "entries": {
      if (!forOpen(s, msg)) return s;
      const old = s.session;
      let from = old.from;
      let entries: Entry[];
      if (msg.older) {
        // Fills [msg.from, old.from) before what is loaded.
        entries = msg.entries.slice(0, Math.max(0, old.from - msg.from)).concat(old.entries);
        from = msg.from;
      } else if (msg.from <= old.from) {
        from = msg.from;
        entries = msg.entries;
      } else {
        entries = old.entries.slice(0, msg.from - old.from).concat(msg.entries);
      }
      return { ...s, session: { ...old, count: msg.count, from, entries, loaded: true } };
    }
    case "append": {
      if (!forOpen(s, msg)) return s;
      const old = s.session;
      const i = msg.n - old.from;
      const e = old.entries[i];
      // Not loaded here, or not words: the next whole `entries` puts it right.
      if (!e || typeof e.text !== "string" || e.text.length < msg.at) return s;
      const entries = old.entries.slice();
      entries[i] = { ...e, text: e.text.slice(0, msg.at) + msg.text };
      return { ...s, session: { ...old, entries } };
    }
    case "commands":
      return forOpen(s, msg) ? { ...s, commands: msg.commands } : s;
    case "files":
      if (!s.session || !Array.isArray(msg.files)) return s;
      return { ...s, files: { place: msg.place, files: msg.files.filter((f) => typeof f === "string"), more: msg.more === true } };
    case "artifact_page": {
      // Only the one asked for last: an older answer, also for the same
      // page, is for an ask given up since.
      const want = s.artifact;
      if (!want || want.id !== msg.id || want.place !== msg.place || want.name !== msg.name) return s;
      if (typeof msg.html === "string") return { ...s, artifact: { ...want, title: msg.title || msg.name, html: msg.html } };
      return { ...s, artifact: { ...want, error: msg.error || "The computer did not send the artifact." } };
    }
    case "subagents":
      return forOpen(s, msg) && Array.isArray(msg.subagents) ? { ...s, subagents: msg.subagents } : s;
    case "subagent_entries": {
      if (!forOpen(s, msg) || s.subagent?.id !== msg.subagent) return s;
      const old = s.subagent;
      return { ...s, subagent: { ...old, loaded: true, count: msg.count, ...page(old.from, old.entries, msg) } };
    }
    case "state": {
      if (!forOpen(s, msg)) return s;
      const { type: _, ...fields } = msg;
      return { ...s, session: { ...s.session, ...fields, elapsedAt: now } };
    }
    case "changes":
      return forOpen(s, msg) ? { ...s, changes: msg.turns } : s;
    case "diff":
      return forOpen(s, msg) ? { ...s, diffs: { ...s.diffs, [`${msg.entry}:${msg.index}`]: msg } } : s;
    case "git": {
      const h = s.history;
      if (!h) return s;
      const failed = typeof msg.error === "string";
      if (msg.ref === h.ask) {
        return { ...s, history: failed ? { ...h, error: msg.error } : { ...h, page: msg.ok as HistoryPage, error: undefined } };
      }
      if (h.undo && msg.ref === h.undo.ask) {
        return { ...s, history: { ...h, undo: failed ? { ...h.undo, error: msg.error } : { ...h.undo, done: msg.ok as PutBack } } };
      }
      return s;
    }
    case "settings":
      return forOpen(s, msg) ? { ...s, settings: msg.settings } : s;
    case "options":
      return { ...s, options: msg };
    case "started":
      return openSession(s, msg.id);
    case "automations":
      return { ...s, automations: { list: msg.list, ...(msg.unsupported ? { cannot: "server" as const } : {}) } };
    case "automation":
      return s.automation?.id === msg.id ? { ...s, automation: { id: msg.id, runs: msg.runs, gone: msg.gone } } : s;
    case "error": {
      const unknown = refused(msg);
      if (refusedAutomations(msg)) return { ...s, automations: { list: [], cannot: "old" } };
      if (refusedOpen(s, msg)) return { ...s, session: { ...s.session, gone: true } };
      if (s.artifact && !s.artifact.html && unknown === "artifact_page") {
        return { ...s, artifact: { ...s.artifact, error: ARTIFACT_TOO_OLD } };
      }
      // The refusal has the call's name, not its number.
      if (s.history && !s.history.page && (unknown === "history" || unknown === "undo")) {
        return { ...s, history: { ...s.history, error: HISTORY_TOO_OLD } };
      }
      return s;
    }
    case "pong":
      return s;
  }
  return s;
}
