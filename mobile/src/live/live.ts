// The Live Activity on iOS, from the phone's side: when one starts, and what
// the computer is told so it can keep it current. It starts silently, only
// while the app is on screen and a session works. From then on the computer's
// pushes change and end it (core/src/phone/live.rs), with the app closed too.
import type { ArakunLiveModule } from "../../modules/push/live";
import type { Link } from "../lib/link";
import type { LinkState } from "../lib/model";
import { asksLine } from "../lib/sessions";

/** The format's version, as core/src/phone/live.rs writes it. */
const VERSION = 1;
/** The least time between two looks: the link's state changes with every word an agent streams. */
export const LOOK_MS = 1000;
/** How long after iOS refused to start one it is asked again. */
export const REFUSED_MS = 60_000;
// iOS takes 4 KB for what an activity shows. The computer cuts at the same lengths.
const TITLE_CHARS = 120;
const ASKS_CHARS = 200;

const cut = (text: string, most: number) => (text.length > most ? `${text.slice(0, most - 1)}…` : text);

/** The sessions the activity is about: a muted one is left out, as the computer does. */
function rows(state: LinkState) {
  const muted = state.me?.muted ?? [];
  return state.inbox.filter((s) => !muted.includes(s.id));
}

const working = (state: LinkState) => rows(state).filter((s) => s.status === "working");

/**
 * What the activity shows until the computer's first update: the session that
 * waits on the person, else the one at work, and how many there are. Null
 * when none works. A failed one is left out: it may be days old.
 */
export function firstUpdate(state: LinkState, now: number): string | null {
  const works = working(state);
  if (!works.length) return null;
  const waits = rows(state).filter((s) => s.status === "needs_input");
  const named = [...(waits.length ? waits : works)].sort((a, b) => (a.updated ?? 0) - (b.updated ?? 0))[0];
  // Only the open session says how long its turn has run; the computer knows the rest.
  const open = state.session?.id === named.id ? state.session : null;
  const since = open?.elapsed_ms != null && open.elapsedAt ? Math.floor((open.elapsedAt - open.elapsed_ms) / 1000) : null;
  return JSON.stringify({
    v: VERSION,
    at: Math.floor(now / 1000),
    id: named.id,
    title: cut(named.title ?? "", TITLE_CHARS),
    status: named.status,
    since,
    asks: cut(waits.length ? asksLine(named) : "", ASKS_CHARS),
    working: works.length,
    waiting: waits.length,
  });
}

export interface LiveDeps {
  native: Pick<ArakunLiveModule, "allowed" | "keys" | "current" | "start" | "end" | "forget">;
  /** The link the screens use now, and a way to hear when it changes (src/lib/api.ts). */
  activeLink(): Link | null;
  subscribeActiveLink(fn: () => void): () => void;
  /** The picked computer; null with none picked. */
  computer(): { label: string; name: string } | null;
  /** Whether the app is on screen: iOS starts an activity only then. */
  onScreen(): boolean;
  /** Where the push service takes updates for an activity's token; null when it takes none. */
  endpoint(token: string): string | null;
}

export interface Live {
  /** Something changed: the app came on screen, or the activity got its push token. */
  look(): void;
  /** The person's switch. Nothing starts before it is known. */
  setWanted(on: boolean): void;
  /** The person took the activity away: it comes back for work that starts after this. */
  swiped(): void;
  /** The phone signed out: the activity ends, and its keys go. */
  signedOut(): void;
  stop(): void;
}

export function startLive(deps: LiveDeps): Live {
  const { native } = deps;
  let wanted: boolean | undefined;
  let link: Link | null = null;
  let off = () => {};
  let timer: ReturnType<typeof setTimeout> | undefined;
  let last = -Infinity;
  let starting = false;
  let refusedAt = -Infinity;
  /** The label of the computer the activity is for; null for one an earlier run of the app started. */
  let label: string | null = null;
  /** The sessions at work when the person took the activity away, until their turns end. */
  let hidden = new Set<string>();
  /** The token this link's computer was told, "" for none; null before it was told anything. */
  let told: string | null = null;
  /** Signed out, until a computer is linked again. */
  let out = false;

  /** Whether the link's computer still pushes to an activity, as far as this phone knows. */
  const held = () => (told === null ? !!link?.getState().me?.live : told !== "");

  /** Tells the computer of `to` where to push, or to stop. Tried again when the link comes back up. */
  async function tell(to: Link, token: string): Promise<void> {
    if (told === token) return;
    const where = token ? deps.endpoint(token) : null;
    const keys = where ? native.keys() : null;
    if (token && !keys) return;
    told = token;
    try {
      await to.fetch("/push", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ live: where ? { endpoint: where, keys } : null }),
      });
    } catch {
      // The link went down: its next "linked" event asks again.
    }
  }

  async function start(state: LinkState, computer: { label: string; name: string }): Promise<void> {
    const first = firstUpdate(state, Date.now());
    if (!first) return;
    starting = true;
    try {
      await native.start(computer.name, first);
      label = computer.label;
    } catch {
      // iOS allows only so many, and none from an app that just left the screen.
      refusedAt = Date.now();
    } finally {
      starting = false;
    }
    if (out) void native.forget();
    // Switched off, or on to another computer, while it started.
    else changed();
  }

  function lookNow(): void {
    timer = undefined;
    last = Date.now();
    if (starting || wanted === undefined) return;
    const now = native.current();
    if (!wanted) {
      if (now) void native.end();
      if (link && held()) void tell(link, "");
      return;
    }
    const computer = deps.computer();
    const state = link?.getState();
    if (!link || !computer || !state?.connected || !state.me) return;
    // An older computer can't update one: better none than one that stands still.
    const able = state.me.live !== undefined;
    const works = working(state);
    hidden = new Set(works.map((s) => s.id).filter((id) => hidden.has(id)));
    if (now && able && now.computer === computer.name && (label ?? computer.label) === computer.label) {
      label = computer.label;
      if (now.token) void tell(link, now.token);
      return;
    }
    if (now) {
      void native.end().then(changed);
      return;
    }
    if (!able) return;
    const news = works.some((s) => !hidden.has(s.id));
    if (news && deps.onScreen() && native.allowed() && Date.now() - refusedAt >= REFUSED_MS) void start(state, computer);
    // Its activity is gone: the computer can stop.
    else if (held()) void tell(link, "");
  }

  // At once, then at most once every LOOK_MS, the last change always.
  function changed(): void {
    if (timer) return;
    const wait = last + LOOK_MS - Date.now();
    if (wait <= 0) lookNow();
    else timer = setTimeout(lookNow, wait);
  }

  function follow(): void {
    const next = deps.activeLink();
    if (next === link) return;
    off();
    link = next;
    told = null;
    if (!next) {
      off = () => {};
      return;
    }
    out = false;
    const offState = next.subscribe(changed);
    const offEvents = next.subscribeEvents((e) => {
      if (e.type !== "linked") return;
      told = null;
      changed();
    });
    off = () => {
      offState();
      offEvents();
    };
    changed();
  }

  const offActive = deps.subscribeActiveLink(follow);
  follow();

  return {
    look: changed,
    setWanted(on) {
      wanted = on;
      hidden.clear();
      refusedAt = -Infinity;
      changed();
    },
    swiped() {
      const state = link?.getState();
      hidden = new Set(state ? working(state).map((s) => s.id) : []);
      changed();
    },
    signedOut() {
      out = true;
      label = null;
      hidden.clear();
      void native.forget();
    },
    stop() {
      clearTimeout(timer);
      off();
      offActive();
    },
  };
}
