// Starts the Live Activity's side of the app on iOS (live.ts). index.ts loads
// it once; it follows whichever link the screens use from then on.
import { useSyncExternalStore } from "react";
import { AppState } from "react-native";

import { ArakunLive } from "../../modules/push/live";
import { accountBase } from "../account/base";
import { pickedComputer } from "../account/picked";
import { liveWantStore } from "../account/store";
import { activeLink, subscribeActiveLink } from "../lib/api";
import { endpoint } from "../push/register";
import { type Live, startLive } from "./live";

const live: Live | null = ArakunLive
  ? startLive({
      native: ArakunLive,
      activeLink,
      subscribeActiveLink,
      computer: () => {
        const c = pickedComputer();
        return c && { label: c.label, name: c.name || c.label };
      },
      onScreen: () => AppState.currentState === "active",
      endpoint: (token) => endpoint(accountBase(), { type: "live", data: token }, __DEV__),
    })
  : null;

let wanted: boolean | undefined;
const listeners = new Set<() => void>();

function set(on: boolean): void {
  wanted = on;
  for (const fn of listeners) fn();
  live?.setWanted(on);
}

if (ArakunLive && live) {
  ArakunLive.addListener("onToken", live.look);
  ArakunLive.addListener("onSwiped", live.swiped);
  AppState.addEventListener("change", live.look);
  // On until the person turns it off.
  void liveWantStore.load().then((kept) => set(kept !== "0"));
}

/** Whether the system lets Arakun show one; null where there is none to show. */
export function liveAllowed(): boolean | null {
  return ArakunLive ? ArakunLive.allowed() : null;
}

/** The person's switch: undefined while it is read. */
export function useLiveWanted(): boolean | undefined {
  return useSyncExternalStore(
    (fn) => {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    () => wanted,
  );
}

export async function setLiveWanted(on: boolean): Promise<void> {
  set(on);
  await liveWantStore.save(on ? null : "0");
}

/** Signed out: the activity ends, and its keys go. */
export function liveSignedOut(): void {
  live?.signedOut();
}
