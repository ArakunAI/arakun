// A button pressed on a notice: the answer goes to the computer without
// opening the session, and the notice then says how it went. The system wakes
// the app for it, in the background when it was not running, and gives it
// about 30 seconds. A notice doesn't name its computer, so each one online is
// asked in turn, the one picked last first, and only the one whose inbox lists
// the session gets the answer. Each has a link of its own, so a link the app
// has open stays up.
import type { Computer } from "../account/picked";
import type { Link } from "../lib/link";
import type { ClientMessage } from "../lib/model";
import { answerMessage, type NoticeAsk } from "./notice";

export type Outcome =
  /** The computer took it. */
  | { k: "answered" }
  /** The request was answered already, or the session moved on. */
  | { k: "gone" }
  /** It never left the phone. */
  | { k: "notSent"; why: string }
  /** It left, but no word came back. */
  | { k: "unsure"; why: string };

/** What the notice says after the answer; null when it goes away. */
export function sentence(o: Outcome): string | null {
  if (o.k === "answered") return null;
  if (o.k === "gone") return "Already answered, or the session moved on.";
  return o.why;
}

/** Whether the buttons stay to try again. An answer that arrived is safe to repeat: the computer says its request is gone. */
export function keepsButtons(o: Outcome): boolean {
  return o.k === "notSent" || o.k === "unsure";
}

export interface AnswerDeps {
  /** The account's computers, asked now: the app's list may be hours old after a wake. Null when signed out. */
  computers(): Promise<Computer[] | null>;
  /** The label of the computer picked last. */
  last(): string | null;
  /** A link of its own to `c`. */
  open(c: Computer): Link;
}

/** Leaves the system some of its 30 seconds to update the notice. */
export const WITHIN_MS = 22_000;
/** How long a computer may take to show its inbox before the next is asked. */
export const FIND_MS = 10_000;

export async function answerFromNotice(
  n: { session: string; ask: NoticeAsk; action: string; typed?: string | null },
  deps: AnswerDeps,
  now: () => number = Date.now,
): Promise<Outcome> {
  const message = answerMessage(n.ask, n.session, n.action, n.typed);
  if (!message) return { k: "notSent", why: "Not sent: the answer was empty." };
  let all: Computer[] | null;
  try {
    all = await deps.computers();
  } catch {
    all = null;
  }
  if (!all) return { k: "notSent", why: "Not sent: sign in to Arakun again." };
  const last = deps.last();
  const online = all.filter((c) => c.online);
  const order = [...online.filter((c) => c.label === last), ...online.filter((c) => c.label !== last)];
  const deadline = now() + WITHIN_MS;
  for (const c of order) {
    if (now() >= deadline) break;
    const outcome = await tryOne(deps.open(c), c, n.session, n.ask.tool_call_id, message, deadline, now);
    if (outcome) return outcome;
  }
  return { k: "notSent", why: "Not sent: Arakun couldn't reach the computer with this session. Open the session to answer." };
}

/** The outcome on this computer, or null when it doesn't have the session (or didn't say in time). */
function tryOne(
  link: Link,
  c: Computer,
  session: string,
  toolCallId: string,
  message: Record<string, unknown>,
  deadline: number,
  now: () => number,
): Promise<Outcome | null> {
  return new Promise((resolve) => {
    let sent = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const unsure: Outcome = { k: "unsure", why: `${c.name} didn't confirm your answer. Open the session to check.` };
    const end = (o: Outcome | null) => {
      clearTimeout(timer);
      offState();
      offEvents();
      link.close();
      resolve(o);
    };
    const wait = (until: number) => {
      clearTimeout(timer);
      timer = setTimeout(() => end(sent ? unsure : null), Math.max(0, until - now()));
    };
    const look = () => {
      const s = link.getState();
      // The inbox comes on its own with every new link, and names the host.
      if (sent || !s.host) return;
      if (!s.inbox.some((x) => x.id === session)) return end(null);
      link.send(message as ClientMessage);
      sent = true;
      wait(deadline);
    };
    const offState = link.subscribe(look);
    const offEvents = link.subscribeEvents((e) => {
      if (e.type === "answered" && sent && e.id === session && e.tool_call_id === toolCallId) end(e.ok ? { k: "answered" } : { k: "gone" });
      else if (e.type === "closed" || e.type === "unpaired") end(sent ? unsure : null);
    });
    wait(Math.min(deadline, now() + FIND_MS));
    look();
  });
}
