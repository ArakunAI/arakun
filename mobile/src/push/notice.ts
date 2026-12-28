// What a notice says once opened, and what can be answered from it without
// opening the session, as docs/superpowers/specs/2026-11-28-answer-from-a-notice-design.md
// says. core/src/phone/notify.rs (`ask`) and core/src/phone/host.rs
// (`answered`) are the computer's half. The iOS notification service
// extension reads the same fields in Swift (modules/push/ios/Shared).

/** A permission's option, as core sends it. */
export interface AskOption {
  id: string;
  name: string;
  /** `allow_once`, `allow_always`, `reject_once` or `reject_always`. */
  kind: string;
}

/** What a phone may answer straight from an `input` notice. */
export type NoticeAsk =
  | { type: "permission"; tool_call_id: string; options: AskOption[] }
  | { type: "question"; tool_call_id: string; choices: string[] };

/** One button on the notice. */
export interface AskAction {
  /** What comes back when it is pressed: `option:<id>`, `choice:<n>` or `reply`. */
  id: string;
  title: string;
  /** Allows a tool call: the phone must be unlocked first. */
  unlock: boolean;
  /** Denies: shown in red. */
  destructive: boolean;
  /** Opens a text field instead of answering at once. */
  typed: boolean;
}

export interface PushNotice {
  /** `done`, `input` or `error` from a computer, `keychain` from the account host; a newer one may send another. */
  kind: string;
  /** The session it is about; empty when it is about an environment or an automation. */
  session: string;
  /** The label of the cloud environment it is about, when it is not about a session. */
  environment: string;
  /** The id of the automation whose run failed, when it is about neither. */
  automation?: string;
  /** The label of the computer that has the automation; missing when it has none. */
  computer?: string;
  title: string;
  body: string;
  /** The environment the session runs in; empty from an older computer. */
  env: string;
  /** How long the turn took, sent with `done` only. */
  secs: number | null;
  ask: NoticeAsk | null;
}

/** No more buttons than core sends. */
const MOST = 3;
export const REPLY_ACTION = "reply";
/** The categories made for notices start with this, so old ones can be told apart. */
export const CATEGORY_PREFIX = "ask.";

const str = (v: unknown) => (typeof v === "string" ? v : "");
const obj = (v: unknown) => (v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : null);

/** Null for what this app can't answer from a notice: an unknown type, no request named, or a permission without options. */
export function readAsk(raw: unknown): NoticeAsk | null {
  const j = obj(raw);
  const id = str(j?.tool_call_id);
  if (!j || !id) return null;
  if (j.type === "permission") {
    const options = (Array.isArray(j.options) ? j.options : []).flatMap((o): AskOption[] => {
      const oid = str(obj(o)?.id);
      if (!oid) return [];
      return [{ id: oid, name: str(obj(o)?.name) || oid, kind: str(obj(o)?.kind) }];
    });
    if (!options.length || options.length > MOST) return null;
    return { type: "permission", tool_call_id: id, options };
  }
  if (j.type === "question") {
    const all = Array.isArray(j.choices) ? j.choices : [];
    const choices = all.filter((c): c is string => typeof c === "string");
    if (choices.length > MOST || choices.some((c) => !c)) return null;
    return { type: "question", tool_call_id: id, choices };
  }
  return null;
}

/** Null without a session, an environment or an automation to open. */
export function readNotice(raw: unknown): PushNotice | null {
  const j = obj(raw);
  const session = str(j?.session);
  const environment = session ? "" : str(j?.environment);
  const automation = session || environment ? "" : str(j?.automation);
  if (!j || !(session || environment || automation)) return null;
  const kind = str(j.kind);
  const secs = typeof j.secs === "number" && Number.isInteger(j.secs) && j.secs >= 0 ? j.secs : null;
  const computer = automation ? str(j.computer) : "";
  return { kind, session, environment, ...(automation ? { automation } : {}), ...(computer ? { computer } : {}), title: str(j.title), body: str(j.body), env: str(j.env), secs, ask: kind === "input" ? readAsk(j.ask) : null };
}

/** What notices replace each other by: one per session, environment or automation. */
export function subject(n: Pick<PushNotice, "session" | "environment" | "automation" | "computer">): string {
  return n.session || n.environment || `automation:${n.computer ?? ""}:${n.automation ?? ""}`;
}

/** The environment, and how long the turn took: `app`, `app · 4m 12s` from a minute up, `app · 42s` under it. */
export function subtitle(env: string, secs: number | null): string {
  if (!env) return "";
  if (secs === null || secs < 0) return env;
  return secs >= 60 ? `${env} · ${Math.floor(secs / 60)}m ${secs % 60}s` : `${env} · ${secs}s`;
}

/** The notice's buttons, in the order the computer sent them. */
export function actions(ask: NoticeAsk): AskAction[] {
  if (ask.type === "permission") {
    return ask.options.map((o) => {
      const allows = o.kind.startsWith("allow");
      return { id: `option:${o.id}`, title: o.name, unlock: allows, destructive: !allows, typed: false };
    });
  }
  if (!ask.choices.length) return [{ id: REPLY_ACTION, title: "Reply", unlock: false, destructive: false, typed: true }];
  return ask.choices.map((c, i) => ({ id: `choice:${i}`, title: c, unlock: false, destructive: false, typed: false }));
}

/** The category with these buttons: the same buttons give the same name, so the few kinds of permission reuse theirs. */
export function category(ask: NoticeAsk): string {
  // FNV-1a, stable across launches.
  let h = 0x811c9dc5;
  for (const a of actions(ask)) {
    for (const ch of `${a.id}\u001f${a.title}\u001f${a.unlock}\u001e`) {
      h = Math.imul(h ^ ch.codePointAt(0)!, 0x01000193) >>> 0;
    }
  }
  return CATEGORY_PREFIX + h.toString(16);
}

/** The message that answers `session`'s request when `action` is pressed; null for an action this ask doesn't have, or an empty reply. */
export function answerMessage(ask: NoticeAsk, session: string, action: string, typed?: string | null): Record<string, unknown> | null {
  if (ask.type === "permission") {
    const option = ask.options.find((o) => `option:${o.id}` === action);
    return option ? { type: "permission", session, option: option.id, tool_call_id: ask.tool_call_id } : null;
  }
  let answer: string | undefined;
  if (action === REPLY_ACTION && !ask.choices.length) answer = (typed ?? "").trim() || undefined;
  else if (/^choice:\d+$/.test(action)) answer = ask.choices[Number(action.slice("choice:".length))];
  return answer ? { type: "answer", session, answers: [answer], tool_call_id: ask.tool_call_id } : null;
}
