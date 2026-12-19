// An answer from a button on a notice (public/sw.js). The worker has no link
// to the computer, so it hands the answer to this page, which sends it over
// its own link and says how it went.

import { activeLink, subscribeActiveLink } from "./api";
import type { Link } from "./link";
import type { LinkEvent, LinkState } from "./model";

/** What the worker hands over: a permission's option, or a question's one answer. */
export interface NoticeReply {
  session: string;
  /** The tool call id of the request the notice is about. */
  call: string;
  option?: string;
  answer?: string;
}

/**
 * "done" once sent, "answered" when the session no longer waits on that
 * request (answered on the computer or elsewhere), "offline" when the computer
 * could not be reached in time.
 */
export type ReplyOutcome = "done" | "answered" | "offline";

/** How long the page waits for its link and the inbox before it gives up. */
export const REPLY_WAIT_MS = 20_000;
/** How long it waits for the computer to take the answer. */
export const TAKEN_WAIT_MS = 5000;

/** Whether `r` is a well-formed answer from the worker. */
export function isNoticeReply(r: unknown): r is NoticeReply {
  if (!r || typeof r !== "object") return false;
  const v = r as Record<string, unknown>;
  const one = typeof v.option === "string" ? v.answer === undefined : typeof v.answer === "string";
  return typeof v.session === "string" && !!v.session && typeof v.call === "string" && !!v.call && one;
}

// What the session's inbox row says of the request: "waits" while it asks
// `call`, "gone" once it asks something else or nothing, "unknown" before
// the inbox came.
function asked(s: LinkState, r: NoticeReply): "waits" | "gone" | "unknown" {
  if (!s.connected || !s.inbox.length) return "unknown";
  const row = s.inbox.find((x) => x.id === r.session);
  return row?.asks?.call === r.call ? "waits" : "gone";
}

/** Resolves with the first `test(state)` that is not undefined, or `fallback` after `ms`. */
function until<T>(link: Link, ms: number, fallback: T, test: (s: LinkState) => T | undefined, onEvent?: (e: LinkEvent) => T | undefined): Promise<T> {
  return new Promise((resolve) => {
    let offState = () => {};
    let offEvents = () => {};
    const finish = (v: T) => {
      clearTimeout(timer);
      offState();
      offEvents();
      resolve(v);
    };
    const timer = setTimeout(() => finish(fallback), ms);
    const check = () => {
      const v = test(link.getState());
      if (v !== undefined) finish(v);
    };
    offState = link.subscribe(check);
    if (onEvent) {
      offEvents = link.subscribeEvents((e) => {
        const v = onEvent(e);
        if (v !== undefined) finish(v);
      });
    }
    check();
  });
}

/**
 * Sends the answer over `link` once the inbox shows the session still asks
 * that request, and waits a moment for the computer to take it.
 */
export async function replyFromNotice(link: Link, r: NoticeReply, wait = REPLY_WAIT_MS, taken = TAKEN_WAIT_MS): Promise<ReplyOutcome> {
  const before = await until<ReplyOutcome | "waits">(link, wait, "offline", (s) => {
    const a = asked(s, r);
    return a === "waits" ? "waits" : a === "gone" ? "answered" : undefined;
  });
  if (before !== "waits") return before;
  // The link drops what it is handed while down.
  if (!link.getState().connected) return "offline";
  const msg =
    r.option !== undefined
      ? { type: "permission", session: r.session, option: r.option, call: r.call }
      : { type: "answer", session: r.session, answers: [r.answer], call: r.call };
  link.send(msg);
  // Sent is enough while the link stays up: the inbox may take longer than
  // this to say so. Once it drops, whether the answer went is not known. An
  // error for the session says the computer refused it, already answered.
  return until<ReplyOutcome>(
    link,
    taken,
    "done",
    (s) => (!s.connected ? "offline" : asked(s, r) === "gone" ? "done" : undefined),
    (e) => (e.type === "error" && e.message === ANSWERED ? "answered" : undefined)
  );
}

/**
 * The id of the option that allows or denies request `call` once. A list of
 * sessions has no options, so the session is opened to read them, and closed
 * again unless `shown` says a screen has it open.
 */
export async function onceOption(
  link: Link,
  id: string,
  call: string,
  want: "allow" | "deny",
  shown: () => boolean,
  wait = REPLY_WAIT_MS
): Promise<string | { why: "offline" | "gone" | "taken" }> {
  if (link.getState().session?.id !== id) link.send({ type: "open", session: id });
  const out = await until<"ok" | "gone" | "offline">(link, wait, "offline", (s) =>
    s.session?.id !== id ? "offline" : s.session.gone ? "gone" : s.session.loaded ? "ok" : undefined
  );
  const asked = link.getState().session?.permission as { tool_call_id?: string; options?: { id: string; kind?: string }[] } | null | undefined;
  if (!shown() && link.getState().session?.id === id) link.send({ type: "close" });
  if (out !== "ok") return { why: out };
  const kind = want === "allow" ? "allow_once" : "reject_once";
  const option = asked?.tool_call_id === call ? asked.options?.find((o) => o.kind === kind) : undefined;
  return option ? option.id : { why: "taken" };
}

/**
 * Allows or denies, once, the request `call` of a session in a list: its
 * option is read from the session, then sent as a notice's button sends it.
 */
export async function answerOnce(link: Link, r: { session: string; call: string }, want: "allow" | "deny", shown: () => boolean, wait = REPLY_WAIT_MS, taken = TAKEN_WAIT_MS): Promise<ReplyOutcome> {
  const option = await onceOption(link, r.session, r.call, want, shown, wait);
  if (typeof option !== "string") return option.why === "offline" ? "offline" : "answered";
  return replyFromNotice(link, { ...r, option }, wait, taken);
}

/** What the computer says to an answer for a request that went (`ANSWERED` in core/src/phone/host.rs). */
const ANSWERED = "That was already answered";

/** The page's link once it has one, or null after `ms`. */
function someLink(ms: number): Promise<Link | null> {
  const now = activeLink();
  if (now) return Promise.resolve(now);
  return new Promise((resolve) => {
    const timer = setTimeout(() => {
      off();
      resolve(null);
    }, ms);
    const off = subscribeActiveLink(() => {
      const link = activeLink();
      if (!link) return;
      clearTimeout(timer);
      off();
      resolve(link);
    });
  });
}

/** Answers what the worker handed over and tells it the outcome on `port`. */
export async function answerForWorker(data: unknown, port: MessagePort | undefined): Promise<void> {
  if (!port) return;
  let outcome: ReplyOutcome = "offline";
  if (isNoticeReply(data)) {
    const link = await someLink(REPLY_WAIT_MS);
    if (link) outcome = await replyFromNotice(link, data);
  }
  port.postMessage({ outcome });
}
