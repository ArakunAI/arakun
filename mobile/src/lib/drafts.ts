// What the page keeps on this phone: drafts, messages waiting for the computer,
// the last place a session started, and the shortcuts. On the account host each computer keeps its own, since a
// draft or a shortcut of one computer means nothing on another.

import { pickedMachine } from "./account";
import { RELAY } from "./globals";
import { HERE } from "./here";
import type { ClientMessage } from "./model";
import { mode } from "./start";
import { toast } from "./toast";

// The keys the old app.js used, so what was kept before the update is still found.
// The colon matters: RELAY.scoped puts the computer before it.
export const DRAFT_KEY = "arakun.draft:";
/** Where the last session started, offered first for the next. */
export const PLACE_KEY = "arakun.place";
export const CUTS_KEY = "arakun.shortcuts";

/** `key` for the computer in use; as it is when served by the computer itself. */
export function kept(key: string): string {
  return RELAY.scoped(key, mode() === "account" ? (pickedMachine()?.label ?? null) : null);
}

// Between computers on the account host there is no key to keep anything under.
function nowhereToKeep(): boolean {
  return mode() === "account" && !pickedMachine();
}

/** What is being written survives a switch of session, a reload, or the phone closing the app. */
export function keepDraft(id: string, text: string): void {
  if (nowhereToKeep()) return;
  try {
    if (text) localStorage.setItem(kept(DRAFT_KEY) + id, text);
    else localStorage.removeItem(kept(DRAFT_KEY) + id);
  } catch {
    // Storage full or off: the draft lives only in memory.
  }
}

export function loadDraft(id: string): string {
  try {
    return localStorage.getItem(kept(DRAFT_KEY) + id) || "";
  } catch {
    return "";
  }
}

/** Messages written while the computer was away, kept until they go out. */
export const WAITING_KEY = "arakun.waiting:";

/** A message kept on the phone while it waits: its text and the id it goes out under. */
export interface Waiting {
  text: string;
  sent?: string;
}

/**
 * The page promised to keep it: it survives a switch of session and a reload.
 * Added one by one, so two pages on one session do not write over each other.
 * False when it could not be kept, and lives only in the page.
 */
export function keepWaiting(id: string, w: Waiting): boolean {
  if (nowhereToKeep()) return false;
  try {
    localStorage.setItem(kept(WAITING_KEY) + id, JSON.stringify([...loadWaiting(id), w]));
    return true;
  } catch {
    toast(`Could not keep the message ${HERE}`);
    return false;
  }
}

export function loadWaiting(id: string): Waiting[] {
  try {
    const v = JSON.parse(localStorage.getItem(kept(WAITING_KEY) + id) || "[]");
    return Array.isArray(v) ? v.filter((w) => w && typeof w.text === "string" && w.text) : [];
  } catch {
    return [];
  }
}

/** Taken off the phone by whoever sends them, so no other page sends them too. */
export function claimWaiting(id: string): Waiting[] {
  const all = loadWaiting(id);
  try {
    localStorage.removeItem(kept(WAITING_KEY) + id);
  } catch {
    // Storage off: nothing was kept to claim.
  }
  return all;
}

/** The sessions with messages waiting on this phone, for the computer in use. */
export function waitingSessions(): string[] {
  try {
    const prefix = kept(WAITING_KEY);
    const ids: string[] = [];
    for (let i = 0; i < localStorage.length; i++) {
      const k = localStorage.key(i);
      if (k?.startsWith(prefix)) ids.push(k.slice(prefix.length));
    }
    return ids;
  } catch {
    return [];
  }
}

/** Sends what waited on this phone for session `id`; gives back what it sent. */
export function sendWaiting(id: string, send: (m: ClientMessage) => void): Waiting[] {
  const out = claimWaiting(id);
  for (const w of out) send({ type: "send", session: id, text: w.text, ...(w.sent ? { sent: w.sent } : {}) });
  return out;
}

/** Once the computer is back, what waited goes out, whichever screen is open. */
export function sendAllWaiting(send: (m: ClientMessage) => void): void {
  for (const id of waitingSessions()) sendWaiting(id, send);
}

/** Where the last session started on this computer, if it was kept. */
export function lastPlacePath(): string | null {
  try {
    return localStorage.getItem(kept(PLACE_KEY));
  } catch {
    return null;
  }
}

export function keepPlace(path: string): void {
  if (nowhereToKeep()) return;
  try {
    localStorage.setItem(kept(PLACE_KEY), path);
  } catch {
    // Storage full or off: the next form starts on the first place.
  }
}

// ---- shortcuts: phrases kept on this phone, to send without typing again ----

export interface Cut {
  id: string;
  name?: string;
  text: string;
  /** Sends on a tap, rather than filling the box. */
  send?: boolean;
  /** How often it was used. */
  n?: number;
}

/** Where a number goes each time the shortcut is used. */
export const BLANK = "{number}";
/** A phrase this short sends on a tap by default. */
export const CUT_SHORT = 24;

export function loadCuts(): Cut[] {
  try {
    const v = JSON.parse(localStorage.getItem(kept(CUTS_KEY)) || "[]");
    return Array.isArray(v) ? v.filter((c) => c && c.id && typeof c.text === "string" && c.text) : [];
  } catch {
    return [];
  }
}

export function storeCuts(cuts: Cut[]): boolean {
  if (nowhereToKeep()) return false;
  try {
    localStorage.setItem(kept(CUTS_KEY), JSON.stringify(cuts));
    return true;
  } catch {
    toast("Could not save the shortcut");
    return false;
  }
}

/** A blank has to be filled first, so that one never sends on a tap. */
export function cutSends(c: Cut): boolean {
  return !!c.send && !c.text.includes(BLANK);
}

export function cutName(text: string): string {
  const t = text.replace(BLANK, "…").replace(/\s+/g, " ").trim();
  return t.length > 28 ? `${t.slice(0, 27).trimEnd()}…` : t;
}
