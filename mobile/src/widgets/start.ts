// Starts the feed of the phone's own widgets on iOS and Android. index.ts
// loads it once; it follows whichever link the screens use from then on.
import { ArakunWidgets } from "../../modules/widgets";
import { pickedComputer } from "../account/picked";
import { activeLink, subscribeActiveLink } from "../lib/api";
import type { WatchSnapshot } from "../watch/format";
import { wakeWatchWidgets } from "../watch/widgets";
import { type Feed, startFeed } from "./feed";

/** Hands the list to the phone's widgets, and to the watch's when what they show changed. */
function write(list: WatchSnapshot): void {
  ArakunWidgets?.set(JSON.stringify(list));
  wakeWatchWidgets(list);
}

const feed: Feed | null = ArakunWidgets
  ? startFeed({
      activeLink,
      subscribeActiveLink,
      computer: () => {
        const c = pickedComputer();
        return c ? c.name || c.label : null;
      },
      write,
    })
  : null;

/** Signed out: the widgets forget the sessions they showed. */
export function widgetsSignedOut(): void {
  feed?.signedOut();
}
