// The one connection to the computer: the sealed socket of the computer's own
// server (`local`, sealed.ts), or a link through the relay to a computer of the
// account (`relay`). Either way every frame is sealed end to end; it sends,
// fetches, keeps the state the computer reported, and tries again while the
// computer is not there.

import { createContext, useContext, useSyncExternalStore } from "react";
import { refusedAutomations, sentAutomation } from "./automations";
import { type Knock, KNOCK_MS, WAKE_FAILED } from "./cloud";
import { type Dial, type Machine, RELAY, type RelayLink } from "./globals";
import {
  type ClientMessage,
  closeSession,
  emptyLink,
  type LinkEvent,
  type LinkState,
  type Me,
  openSession,
  reduce,
  type ServerMessage,
  tookMe,
  watchSubagent,
  askArtifact,
  askHistory,
  askUndo,
  refusedOpen,
} from "./model";
import { openSealed, type SealedLink } from "./sealed";
import { forgetToken, keepPin, loadPin, loadToken } from "./token";

export type { LinkEvent, LinkState } from "./model";

// A socket of the computer's own is pinged this often and given up on after
// this long without a word, or when it does not open in time. A dead network
// can leave it looking open for minutes, and closing it can take as long, so
// the page lets go of it and tries again at once.
export const LOCAL_PING_MS = 15_000;
/** How many entries of an environment's history the phone asks for. */
export const HISTORY_PAGE = 30;
export const LOCAL_SILENT_MS = 40_000;
export const LOCAL_OPEN_MS = 15_000;
const RETRY_FIRST_MS = 500;
const RETRY_MOST_MS = 8000;
/**
 * How long after the service said a cloud environment is up the link waits
 * for it before it stops saying it wakes; the next task asks again.
 */
export const WAKE_WAIT_MS = 60_000;
/** How long a knock may go unanswered, a little past the page's own deadline for it. */
const KNOCK_GIVE_UP_MS = KNOCK_MS + 5_000;

// Relay endings that another try would not change.
const FINAL = new Set(["signed_out", "refused", "untrusted"]);

export interface LinkOptions {
  mode: "local" | "relay";
  /** The computer to reach through the relay; needed for `relay`. */
  machine?: Machine;
  /** Tests pass fakes; the page uses the browser's own. */
  WebSocketImpl?: typeof WebSocket;
  openSealedImpl?: typeof openSealed;
  /** Opens the relay's socket in place of the page's way (relay.js `open`). */
  dial?: Dial;
  /** Whether the app is on screen, and when that changes; the page's document by default. */
  visibility?: Visibility;
  /**
   * Asks the account host to wake the computer (POST
   * /cloud/machines/<label>/wake). The relay link opens with `wake=1`, which
   * keeps a cloud environment awake no longer than its last use, so a task
   * started while it sleeps asks for the wake itself.
   */
  knock?: () => Promise<Knock>;
}

export interface Visibility {
  visible(): boolean;
  /**
   * Calls `changed` when the app goes on or off screen, and `back` when it
   * comes back some other way (online again); gives back what stops both.
   */
  watch(changed: (visible: boolean) => void, back: () => void): () => void;
}

/** The page's: the document's visibility; back online, or back from the cache. */
const pageVisibility: Visibility = {
  visible: () => document.visibilityState === "visible",
  watch(changed, back) {
    const onChange = () => changed(document.visibilityState === "visible");
    document.addEventListener("visibilitychange", onChange);
    window.addEventListener("online", back);
    window.addEventListener("pageshow", back);
    return () => {
      document.removeEventListener("visibilitychange", onChange);
      window.removeEventListener("online", back);
      window.removeEventListener("pageshow", back);
    };
  },
};

export interface Link {
  subscribe(fn: () => void): () => void;
  subscribeEvents(fn: (e: LinkEvent) => void): () => void;
  getState(): LinkState;
  /**
   * Sends when the link is up, drops it otherwise; a `start` waits for the
   * computer instead, and asks it to wake. `open` and `close` also open and
   * close the session in the state.
   */
  send(msg: ClientMessage): void;
  /** A task starts while the computer is away: a sleeping cloud environment is asked to wake, once. */
  wake(): void;
  /** What would be an HTTP request to the computer. */
  fetch(path: string, init?: RequestInit): Promise<Response>;
  /** Back on screen or back online: an attempt that was waiting goes now. */
  reconnectNow(): void;
  /** The Retry button, and after pairing: start over now, also mid-attempt. */
  retryNow(): void;
  /** The session `id` was opened from a notification, which may be another computer's. */
  watchNotice(id: string): void;
  /** Keeps what the computer just said about this phone, such as the muted list. */
  setMe(patch: Partial<Me>): void;
  close(): void;
}

type Channel = SealedLink | RelayLink;

export function createLink(opts: LinkOptions): Link {
  const sealed = opts.openSealedImpl ?? openSealed;
  const visibility = opts.visibility ?? pageVisibility;
  let state = emptyLink();
  const listeners = new Set<() => void>();
  const eventListeners = new Set<(e: LinkEvent) => void>();
  let channel: Channel | null = null;
  let retry = RETRY_FIRST_MS;
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  // The session a notification tap opened, until the computer answers for it.
  let noticeOpen = "";
  let ended = false;
  // The number of the last artifact page asked for.
  let artifactAsks = 0;
  // The number of the last git call, which its answer carries back.
  let gitAsks = 0;
  // A session started while the computer was away, sent once it is back.
  let heldStart: ClientMessage | null = null;
  // The service said there is nothing to wake: a computer of the person's own.
  let nothingToWake = false;
  // The number of the last knock, so a late answer to an earlier one is not taken.
  let knocks = 0;
  let wakeTimer: ReturnType<typeof setTimeout> | undefined;

  const set = (next: LinkState) => {
    if (next === state) return;
    state = next;
    for (const fn of listeners) fn();
  };
  const emit = (e: LinkEvent) => {
    for (const fn of eventListeners) fn(e);
  };
  // Every open asks for `append`: a streaming reply then comes as its new
  // words, not whole each time. A computer without it sends `entries`.
  const raw = (msg: unknown) => {
    const m = msg as ClientMessage;
    channel?.send(m && m.type === "open" ? { ...m, append: true } : msg);
  };

  function handle(msg: ServerMessage) {
    if (noticeOpen) {
      const tapped = RELAY.noticeOutcome(noticeOpen, msg as { type?: string; id?: string });
      if (tapped !== "unrelated") {
        const id = noticeOpen;
        noticeOpen = "";
        if (tapped === "elsewhere" && state.session?.id === id) {
          // This computer does not have the session: the notification came from another.
          set(closeSession(state));
          emit({ type: "session-elsewhere", id });
          emit({ type: "toast", text: RELAY.noticeElsewhere() });
          return;
        }
      }
    }
    // Refused before it came: the screen says so, no toast on top.
    const refused = msg.type === "error" && (refusedOpen(state, msg) || refusedAutomations(msg.message));
    set(reduce(state, msg));
    if (msg.type === "started") {
      noticeOpen = "";
      raw({ type: "open", session: msg.id });
      emit({ type: "started", id: msg.id });
    } else if (msg.type === "answered") {
      emit({ type: "answered", id: msg.id, tool_call_id: msg.tool_call_id, ok: msg.ok });
    } else if (msg.type === "unsent") {
      // Said under the message itself, not as a toast.
      emit({ type: "unsent", session: msg.id, sent: msg.sent, message: msg.message });
    } else if (msg.type === "automation_ran") {
      emit({ ...msg, type: "ran" });
    } else if (msg.type === "error" && !refused) {
      emit({ type: "error", message: msg.message });
      emit({ type: "toast", text: msg.message });
    }
  }

  // The computer is there and knows us: pick up where it was.
  function linked() {
    clearTimeout(wakeTimer);
    knocks++;
    set({ ...state, connected: true, pcOffline: null, waking: false, wakeRefused: "" });
    retry = RETRY_FIRST_MS;
    if (state.session) raw({ type: "open", session: state.session.id });
    // A new connection watches no subagent: the open one is asked for again.
    if (state.session && state.subagent) raw({ type: "subagent", session: state.session.id, subagent: state.subagent.id });
    // An artifact asked for and not come: its answer was lost with the connection.
    const page = state.artifact;
    if (page && page.html === undefined && page.error === undefined) {
      raw({ type: "artifact_page", place: page.place, name: page.name, id: page.id });
    }
    // The socket stays up in the background; the computer must know, or it
    // would skip the push for the session shown here.
    if (!visibility.visible()) raw({ type: "visible", visible: false });
    if (heldStart) {
      raw(heldStart);
      heldStart = null;
    }
    emit({ type: "linked" });
  }

  // Asks once for the computer the relay says is away; a computer of the
  // person's own has nothing to wake, and its link just waits.
  function wake() {
    if (!opts.knock || nothingToWake || state.connected || state.waking || state.pcOffline === null) return;
    const knock = ++knocks;
    set({ ...state, waking: true, wakeRefused: "" });
    const answered = (k: Knock) => {
      if (ended || knock !== knocks || state.connected) return;
      clearTimeout(wakeTimer);
      // Answered once: a late answer after the deadline is not taken.
      knocks++;
      if ("none" in k) {
        nothingToWake = true;
        set({ ...state, waking: false });
      } else if ("signedOut" in k) {
        // As when the relay turns the session down: the account is asked, and signs out.
        set({ ...state, waking: false });
        emit({ type: "closed", kind: "signed_out", detail: "" });
      } else if ("failed" in k) {
        // What waits keeps waiting: it goes if the computer comes back anyway.
        set({ ...state, waking: false });
        emit({ type: "toast", text: WAKE_FAILED });
      } else if ("refused" in k) {
        set({ ...state, waking: false, wakeRefused: k.refused });
        emit({ type: "wake-refused", message: k.refused });
        emit({ type: "toast", text: k.refused });
        // The start form keeps what was written and can send again.
        if (heldStart) {
          heldStart = null;
          emit({ type: "error", message: k.refused });
        }
      } else {
        // Up: the relay says so next, and `linked` ends the waking.
        const up = knocks;
        wakeTimer = setTimeout(() => {
          if (up === knocks && !state.connected) set({ ...state, waking: false });
        }, WAKE_WAIT_MS);
      }
    };
    // A knock that never answers is given up on, so the next task asks again.
    clearTimeout(wakeTimer);
    wakeTimer = setTimeout(() => answered({ failed: true }), KNOCK_GIVE_UP_MS);
    void opts.knock().then(answered, () => answered({ failed: true }));
  }

  // The computer is not there: try again, waiting a little longer each time.
  function lost() {
    if (ended) return;
    set({ ...state, connected: false });
    clearTimeout(retryTimer);
    retryTimer = setTimeout(connect, retry);
    retry = Math.min(retry * 2, RETRY_MOST_MS);
  }

  // The sealed socket checks the computer's key before the token goes in;
  // the computer's answer tells a token it refused from a computer that is off.
  function openLocal(token: string): Channel {
    // Wall-clock time: a phone that slept counts the time it slept.
    let heard = Date.now();
    let pinger: ReturnType<typeof setInterval> | undefined;
    const quiet = () => {
      clearInterval(pinger);
      clearTimeout(opening);
    };
    const giveUp = () => {
      quiet();
      self.close();
      if (channel === self) {
        channel = null;
        lost();
      }
    };
    const opening = setTimeout(giveUp, LOCAL_OPEN_MS);
    const self: SealedLink = sealed(
      { label: loadPin(), greeting: { auth: { token } }, WebSocketImpl: opts.WebSocketImpl },
      {
        onopen: async (_answer, label) => {
          clearTimeout(opening);
          // Paired before the socket was sealed: the key met now is the one from now on.
          if (!loadPin()) keepPin(label);
          heard = Date.now();
          pinger = setInterval(() => {
            if (Date.now() - heard > LOCAL_SILENT_MS) return giveUp();
            self.send({ type: "ping" });
          }, LOCAL_PING_MS);
          try {
            const res = await self.fetch("/me", {});
            if (res.ok) set(tookMe(state, (await res.json()) as Me));
          } catch {
            // The link closed meanwhile; onclose takes it from here.
            return;
          }
          if (channel === self) linked();
        },
        onmessage: (msg: ServerMessage) => {
          heard = Date.now();
          if (channel === self) handle(msg);
        },
        onclose: ({ kind, detail }) => {
          quiet();
          if (channel !== self) return;
          channel = null;
          set({ ...state, connected: false });
          if (kind === "refused") {
            forgetToken();
            return emit({ type: "unpaired", message: "This phone is no longer paired. Pair it again from Arakun." });
          }
          if (kind === "untrusted") {
            // Another machine answered, or the computer's key changed: the
            // token stays here, and does not go to whoever this is.
            return emit({
              type: "unpaired",
              message: `The computer at this address did not answer with the key this phone was paired with (${detail}). Pair this phone again from Arakun.`,
            });
          }
          lost();
        },
      },
    );
    return self;
  }

  // Through the relay the session (the page's cookie, or the native app's
  // header in `dial`) lets the socket in, and the channel is the computer's
  // client once the handshake is done; `/me` follows.
  function openRelay(): RelayLink {
    if (!opts.machine) throw new Error("a relay link needs a machine");
    const rl: RelayLink = RELAY.open(opts.machine, {
      onopen: async () => {
        try {
          const res = await rl.fetch("/me", {});
          if (res.ok) set(tookMe(state, (await res.json()) as Me));
        } catch {
          // The link closed meanwhile; onclose takes it from here.
          return;
        }
        if (channel === rl) linked();
      },
      onmessage: (msg: ServerMessage) => {
        if (channel === rl) handle(msg);
      },
      onstatus: ({ pc, since }: { pc: boolean; since?: number | null }) => {
        const away = since ? Math.floor(since / 1000) : Math.floor(Date.now() / 1000);
        set({ ...state, connected: false, pcOffline: pc ? null : away });
      },
      onclose: ({ kind, detail }: { kind: string; detail: string }) => {
        if (channel !== rl) return;
        channel = null;
        set({ ...state, connected: false, pcOffline: null });
        if (FINAL.has(kind)) {
          clearTimeout(wakeTimer);
          knocks++;
          set({ ...state, waking: false });
          return emit({ type: "closed", kind, detail });
        }
        if (kind === "limit") emit({ type: "toast", text: `The relay is busy (${detail}). Trying again in a moment.` });
        lost();
      },
    }, opts.dial);
    return rl;
  }

  function api(path: string, init: RequestInit = {}): Promise<Response> {
    if (!channel || !channel.ready) return Promise.reject(new Error("not connected"));
    return channel.fetch(path, { method: init.method, body: init.body ?? undefined });
  }

  function connect() {
    clearTimeout(retryTimer);
    retryTimer = undefined;
    if (ended) return;
    if (opts.mode === "relay") {
      channel = openRelay();
      return;
    }
    const token = loadToken();
    if (!token) return emit({ type: "unpaired", message: "" });
    channel = openLocal(token);
  }

  function reconnectNow() {
    if (!retryTimer) return;
    retry = RETRY_FIRST_MS;
    void connect();
  }

  const unwatch = visibility.watch((visible) => {
    raw({ type: "visible", visible });
    if (visible) reconnectNow();
  }, reconnectNow);

  // After the caller had its turn to subscribe: a missing token is an event.
  queueMicrotask(() => void connect());

  return {
    subscribe(fn) {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    subscribeEvents(fn) {
      eventListeners.add(fn);
      return () => eventListeners.delete(fn);
    },
    getState: () => state,
    send(msg) {
      if (msg.type === "open" && typeof msg.session === "string") {
        // A session opened by hand is not the one a notification tap waits on.
        noticeOpen = "";
        set(openSession(state, msg.session));
      } else if (msg.type === "close") {
        noticeOpen = "";
        set(closeSession(state));
      } else if (msg.type === "subagent") {
        set(watchSubagent(state, typeof msg.subagent === "string" ? msg.subagent : null));
      } else if (msg.type === "start" && !state.connected) {
        heldStart = msg;
        wake();
        return;
      } else if (msg.type === "artifact_page" && typeof msg.place === "string" && typeof msg.name === "string") {
        // Numbered, so a late answer to an earlier ask of the same page is not taken for this one.
        const id = ++artifactAsks;
        set(askArtifact(state, msg.place, msg.name, id));
        raw({ ...msg, id });
        return;
      } else if (msg.type === "history" && typeof msg.place === "string") {
        // The screen asks by folder; the computer answers a numbered git call.
        const ref = ++gitAsks;
        set(askHistory(state, msg.place, ref));
        raw({ type: "git", ref, place: msg.place, call: { op: "history", limit: HISTORY_PAGE } });
        return;
      } else if (msg.type === "undo" && typeof msg.n === "number" && state.history) {
        const ref = ++gitAsks;
        const place = state.history.place;
        set(askUndo(state, msg.n, ref));
        raw({ type: "git", ref, place, call: { op: "undo", n: msg.n } });
        return;
      } else {
        set(sentAutomation(state, msg));
      }
      raw(msg);
    },
    fetch: api,
    wake,
    setMe(patch) {
      if (state.me) set({ ...state, me: { ...state.me, ...patch } });
    },
    reconnectNow,
    retryNow() {
      channel?.close();
      channel = null;
      set({ ...state, connected: false });
      retry = RETRY_FIRST_MS;
      void connect();
    },
    watchNotice(id) {
      noticeOpen = id;
    },
    close() {
      ended = true;
      clearTimeout(retryTimer);
      clearTimeout(wakeTimer);
      channel?.close();
      channel = null;
      unwatch();
    },
  };
}

/** The link the screens below use. */
export const LinkContext = createContext<Link | null>(null);

/** A part of the link's state; `select` must return a part, not a new object. */
export function useLink<T>(select: (s: LinkState) => T): T {
  const link = useContext(LinkContext);
  if (!link) throw new Error("useLink needs a LinkContext above it");
  return useSyncExternalStore(link.subscribe, () => select(link.getState()));
}
