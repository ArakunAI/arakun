// Between a paired watch and the computer. The watch asks (format.ts
// `WatchCommand`), the bridge answers over a relay link of its own and keeps
// sending what changes. Its own link, because a link has one open session
// and the session screen shows whichever it is: the watch must not move it.

import type { Link } from "../lib/link";
import type { LinkEvent, LinkState } from "../lib/model";
import { replyFromNotice } from "../lib/reply";
import { snapshot, readCommand, type WatchCommand, type WatchComputer, type WatchReply, type WatchSession, type WatchSnapshot, watchSession } from "./format";

/** How long the link stays up after the watch's last command. The watch asks again while it is on screen. */
export const IDLE_MS = 60_000;
/** The least time between two posts of the same kind. */
export const POST_MS = 1000;
/** How long a command waits for the computer, inside the 30 s iOS gives a woken app. */
export const WAIT_MS = 20_000;

export interface BridgeDeps {
  /** A new link to the computer picked, its name and its label; null while signed out or with none picked. */
  dial(): Promise<{ link: Link; computer: string; label: string } | null>;
  /** The account's computers; null when the account can't be asked. */
  computers(): Promise<WatchComputer[] | null>;
  /** Picks the computer with `label` for the phone and the watch; false when the account has none. */
  pick(label: string): Promise<boolean>;
  /** Hands the watch a snapshot or the open session. */
  post(msg: WatchSnapshot | WatchSession): void;
}

export interface Bridge {
  /** Runs what the watch asked and says how it went. */
  command(json: unknown): Promise<WatchReply>;
  /** `command` for the text the native side hands over, answered as text. */
  commandText(text: string): Promise<string>;
  /** The phone signed out: the link goes, and the watch forgets what it had. */
  signedOut(): void;
}

const seconds = () => Math.floor(Date.now() / 1000);

/** Resolves with the first `test(state)` that is not undefined, or `fallback` after `ms`. */
function until<T>(link: Link, ms: number, fallback: T, test: (s: LinkState) => T | undefined): Promise<T> {
  return new Promise((resolve) => {
    const finish = (v: T) => {
      clearTimeout(timer);
      off();
      resolve(v);
    };
    const timer = setTimeout(() => finish(fallback), ms);
    const off = link.subscribe(() => {
      const v = test(link.getState());
      if (v !== undefined) finish(v);
    });
    const now = test(link.getState());
    if (now !== undefined) finish(now);
  });
}

/** Resolves with the first `test(event)` that is not undefined, or `fallback` after `ms`. */
function untilEvent<T>(link: Link, ms: number, fallback: T, test: (e: LinkEvent) => T | undefined): Promise<T> {
  return new Promise((resolve) => {
    const finish = (v: T) => {
      clearTimeout(timer);
      off();
      resolve(v);
    };
    const timer = setTimeout(() => finish(fallback), ms);
    const off = link.subscribeEvents((e) => {
      const v = test(e);
      if (v !== undefined) finish(v);
    });
  });
}

/**
 * Calls `fn` at once, then at most once every `ms`, the last call always.
 * Only a call where `fn` posted (returned true) counts.
 */
function throttle(fn: () => boolean, ms: number) {
  let last = -Infinity;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const run = () => {
    timer = undefined;
    if (fn()) last = Date.now();
  };
  return {
    call() {
      if (timer) return;
      const wait = last + ms - Date.now();
      if (wait <= 0) run();
      else timer = setTimeout(run, wait);
    },
    cancel() {
      clearTimeout(timer);
      timer = undefined;
    },
  };
}

export function createBridge(deps: BridgeDeps): Bridge {
  type Held = { link: Link; computer: string; label: string; off: () => void };
  let held: Held | null = null;
  /** The dial under way, so two commands at once share it. */
  let dialing: Promise<Held | null> | null = null;
  let idle: ReturnType<typeof setTimeout> | undefined;
  /** The session the watch has open, which it is sent as it changes. */
  let watching: string | null = null;
  /** The account's computers, once the watch asked; they outlive the link, which a pick replaces. */
  let computers: WatchComputer[] | undefined;

  // What went last of each kind, without its time: the link's state changes
  // with every word an agent streams, and the watch needs only real changes.
  // Cleared when the watch asks, which always gets an answer.
  let sentSnapshot = "";
  let sentSession = "";

  const postSnapshot = throttle(() => {
    if (!held) return false;
    const next = snapshot(held.link.getState(), held.computer, seconds(), { label: held.label, computers });
    const same = JSON.stringify({ ...next, at: 0 });
    if (same === sentSnapshot) return false;
    sentSnapshot = same;
    deps.post(next);
    return true;
  }, POST_MS);
  const postSession = throttle(() => {
    const state = held?.link.getState();
    const open = state && state.session?.id === watching && state.session.loaded ? watchSession(state) : null;
    const same = open ? JSON.stringify(open) : "";
    if (!open || same === sentSession) return false;
    sentSession = same;
    deps.post(open);
    return true;
  }, POST_MS);

  function release() {
    clearTimeout(idle);
    postSnapshot.cancel();
    postSession.cancel();
    watching = null;
    sentSnapshot = sentSession = "";
    if (!held) return;
    held.off();
    held.link.close();
    held = null;
  }

  /** The watch's link, opened on its first command and let go once it is quiet. */
  function hold(): Promise<Held | null> {
    clearTimeout(idle);
    idle = setTimeout(release, IDLE_MS);
    if (held) return Promise.resolve(held);
    dialing ??= deps
      .dial()
      .then((dialed): Held | null => {
        if (!dialed) return null;
        const off = dialed.link.subscribe(() => {
          postSnapshot.call();
          if (watching) postSession.call();
        });
        held = { ...dialed, off };
        return held;
      })
      .finally(() => {
        dialing = null;
      });
    return dialing;
  }

  /**
   * The id of the option that allows or denies request `call` once. The list
   * has no options, so the session is opened to read them, and closed again
   * unless the watch has it open.
   */
  async function choice(link: Link, id: string, call: string, want: "allow" | "deny"): Promise<string | { why: "offline" | "gone" | "taken" }> {
    if (link.getState().session?.id !== id) link.send({ type: "open", session: id });
    const out = await until<"ok" | "gone" | "offline">(link, WAIT_MS, "offline", (s) =>
      s.session?.id !== id ? "offline" : s.session.gone ? "gone" : s.session.loaded ? "ok" : undefined
    );
    const asked = link.getState().session?.permission as { tool_call_id?: string; options?: { id: string; kind?: string }[] } | null | undefined;
    if (watching !== id && link.getState().session?.id === id) link.send({ type: "close" });
    if (out !== "ok") return { why: out };
    const kind = want === "allow" ? "allow_once" : "reject_once";
    const option = asked?.tool_call_id === call ? asked.options?.find((o) => o.kind === kind) : undefined;
    return option ? option.id : { why: "taken" };
  }

  async function run(c: WatchCommand): Promise<WatchReply> {
    const h = await hold();
    if (!h) {
      deps.post(snapshot(null, null, seconds()));
      return c.do === "list" ? { ok: true } : { ok: false, why: "offline" };
    }
    switch (c.do) {
      case "list":
        sentSnapshot = "";
        postSnapshot.call();
        return { ok: true };
      case "computers": {
        const all = await deps.computers();
        if (!all) return { ok: false, why: "offline" };
        computers = all;
        sentSnapshot = "";
        postSnapshot.call();
        return { ok: true };
      }
      case "pick": {
        if (!(await deps.pick(c.label))) return { ok: false, why: "gone" };
        // The old computer's link goes; the next snapshot is the new one's.
        release();
        if (!(await hold())) return { ok: false, why: "offline" };
        postSnapshot.call();
        return { ok: true };
      }
      case "start": {
        // The link keeps a start for a cloud computer that has to wake first.
        const started = untilEvent<string | null>(h.link, WAIT_MS, null, (e) => (e.type === "started" ? e.id : undefined));
        h.link.send({ type: "start", env: c.env, text: c.text });
        const id = await started;
        return id ? { ok: true, id } : { ok: false, why: "offline" };
      }
      case "open": {
        watching = c.id;
        if (h.link.getState().session?.id !== c.id) h.link.send({ type: "open", session: c.id });
        const out = await until<"ok" | "gone" | "offline">(h.link, WAIT_MS, "offline", (s) =>
          s.session?.id !== c.id ? "offline" : s.session.gone ? "gone" : s.session.loaded ? "ok" : undefined
        );
        if (out !== "ok") return { ok: false, why: out };
        sentSession = "";
        postSession.call();
        return { ok: true };
      }
      case "close":
        watching = null;
        postSession.cancel();
        if (h.link.getState().session?.id === c.id) h.link.send({ type: "close" });
        return { ok: true };
      case "send":
      case "stop": {
        // The link drops what it is handed while down.
        const up = await until(h.link, WAIT_MS, false, (s) => (s.connected ? true : undefined));
        if (!up) return { ok: false, why: "offline" };
        h.link.send(c.do === "send" ? { type: "send", session: c.id, text: c.text } : { type: "cancel", session: c.id, keep_queue: true });
        return { ok: true };
      }
      case "answer": {
        let answer: { option: string } | { answer: string };
        if ("choice" in c) {
          const option = await choice(h.link, c.id, c.call, c.choice);
          if (typeof option !== "string") return { ok: false, why: option.why };
          answer = { option };
        } else {
          answer = "option" in c ? { option: c.option } : { answer: c.text };
        }
        // As a notice's buttons answer: only while the session still asks it.
        const out = await replyFromNotice(h.link, { session: c.id, call: c.call, ...answer });
        return out === "done" ? { ok: true } : { ok: false, why: out === "answered" ? "taken" : "offline" };
      }
    }
  }

  return {
    async command(json) {
      const c = readCommand(json);
      const rid = json && typeof json === "object" && typeof (json as { rid?: unknown }).rid === "string" ? { rid: (json as { rid: string }).rid } : {};
      if (c === "update") return { ok: false, why: "update", ...rid };
      if (!c) return { ok: false, why: "bad", ...rid };
      return { ...(await run(c)), ...rid };
    },
    async commandText(text) {
      let json: unknown = null;
      try {
        json = JSON.parse(text);
      } catch {
        // Not JSON: refused below as no command.
      }
      return JSON.stringify(await this.command(json));
    },
    signedOut() {
      release();
      computers = undefined;
      deps.post(snapshot(null, null, seconds()));
    },
  };
}
