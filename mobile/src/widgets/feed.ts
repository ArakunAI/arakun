// Keeps the list the phone's widgets draw current while the app runs: it
// follows the link the screens use and writes the watch format's snapshot
// whenever what it says changes. With the app closed a notice does it
// (patch.ts). The widgets only draw: the protocol stays in the app.

import type { Link } from "../lib/link";
import { type WatchSnapshot, widgetSnapshot } from "../watch/format";

/** The least time between two writes. */
export const WRITE_MS = 1000;

export interface FeedDeps {
  /** The link the screens use now, and a way to hear when it changes (src/lib/api.ts). */
  activeLink(): Link | null;
  subscribeActiveLink(fn: () => void): () => void;
  /** The picked computer's name; null with none picked. */
  computer(): string | null;
  /** Hands the widgets the list. */
  write(list: WatchSnapshot): void;
}

export interface Feed {
  /** The phone signed out: the widgets forget the list. */
  signedOut(): void;
  stop(): void;
}

const seconds = () => Math.floor(Date.now() / 1000);

export function startFeed(deps: FeedDeps): Feed {
  let link: Link | null = null;
  let off = () => {};
  let timer: ReturnType<typeof setTimeout> | undefined;
  let last = -Infinity;
  /** What was written last, without its time: the link's state changes with every word an agent streams. */
  let written = "";

  function write() {
    timer = undefined;
    const state = link?.getState();
    const computer = deps.computer();
    // Before the computer's first list the link has nothing to say: the widgets keep what they had.
    if (!state || !computer || (!state.connected && !state.inbox.length)) return;
    const list = widgetSnapshot(state, computer, seconds());
    const same = JSON.stringify({ ...list, at: 0 });
    if (same === written) return;
    written = same;
    last = Date.now();
    deps.write(list);
  }

  // At once, then at most once every WRITE_MS, the last change always.
  function changed() {
    if (timer) return;
    const wait = last + WRITE_MS - Date.now();
    if (wait <= 0) write();
    else timer = setTimeout(write, wait);
  }

  function follow() {
    const next = deps.activeLink();
    if (next === link) return;
    off();
    link = next;
    off = next ? next.subscribe(changed) : () => {};
    if (next) changed();
  }

  const offActive = deps.subscribeActiveLink(follow);
  follow();

  return {
    signedOut() {
      clearTimeout(timer);
      timer = undefined;
      written = "";
      deps.write(widgetSnapshot(null, null, seconds()));
    },
    stop() {
      clearTimeout(timer);
      off();
      offActive();
    },
  };
}
