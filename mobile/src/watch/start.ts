// Starts the bridge to a paired watch on iOS and Android. index.ts loads it
// before anything else, so a command that woke the app is heard: on iOS as
// the module's `command` event, on Android as the headless task the module's
// listener service starts.
import { AppRegistry, Platform } from "react-native";

import { ArakunWatch, WATCH_TASK } from "../../modules/watch";
import { AccountClient } from "../account/client";
import { type Computer, loadPicked, pick, pickedComputer } from "../account/picked";
import { relayLink } from "../account/relay";
import { AccountSession } from "../account/session";
import { pickedComputerStore, secureSessionStore } from "../account/store";
import { type Bridge, createBridge } from "./bridge";
import { type WatchSession, type WatchSnapshot, widgetKey } from "./format";

/** A link of the watch's own to the computer picked, as a notice's answer opens one (src/push/notices.ts). */
async function dialPicked() {
  const [session] = await Promise.all([AccountSession.open(new AccountClient(), secureSessionStore), loadPicked(pickedComputerStore)]);
  const computer = pickedComputer();
  if (!session.signedIn || !computer) return null;
  return { link: relayLink(computer, session.client.base, () => session.token), computer: computer.name || computer.label, label: computer.label };
}

/** The account's computers; null when signed out or the account can't be reached. */
async function askComputers(): Promise<Computer[] | null> {
  const session = await AccountSession.open(new AccountClient(), secureSessionStore);
  if (!session.signedIn) return null;
  try {
    return (await session.call((c, t) => c.machines(t))) as Computer[];
  } catch {
    return null;
  }
}

async function computers() {
  const all = await askComputers();
  return all && all.map((c) => ({ label: c.label, name: c.name || c.label, online: c.online === true }));
}

/** Picks the account's computer `label`, for the phone and its watch alike. */
async function pickLabel(label: string): Promise<boolean> {
  const found = (await askComputers())?.find((c) => c.label === label);
  if (!found) return false;
  await loadPicked(pickedComputerStore);
  pick(found);
  return true;
}

/** What the watch's widgets last showed (`widgetKey`). */
let shown = "";

/** Hands the watch a snapshot or the open session, and wakes its widgets when what they show changed. */
export function postToWatch(m: WatchSnapshot | WatchSession): void {
  const native = ArakunWatch;
  if (!native) return;
  const json = JSON.stringify(m);
  if ("entries" in m) return native.post("session", json);
  native.post("snapshot", json);
  wakeWatchWidgets(m);
}

/**
 * Wakes the watch's widgets with `list` when what they show changed. The
 * widgets' own feed calls it too (src/widgets/start.ts), so they follow the
 * phone app while the watch app is closed.
 */
export function wakeWatchWidgets(list: WatchSnapshot): void {
  const key = widgetKey(list);
  if (key === shown) return;
  shown = key;
  ArakunWatch?.complication?.(JSON.stringify(list));
}

let bridge: Bridge | null = null;

function theBridge(): Bridge | null {
  const native = ArakunWatch;
  if (!native) return null;
  bridge ??= createBridge({ dial: dialPicked, computers, pick: pickLabel, post: postToWatch });
  return bridge;
}

async function answer(id: string, json: string): Promise<void> {
  const b = theBridge();
  if (b) ArakunWatch?.reply(id, await b.commandText(json));
}

/** Signed out: the watch forgets the sessions it showed. */
export function watchSignedOut(): void {
  theBridge()?.signedOut();
}

if (ArakunWatch) {
  if (Platform.OS === "android") {
    AppRegistry.registerHeadlessTask(WATCH_TASK, () => (data: { id?: string; json?: string }) => (data.id && data.json ? answer(data.id, data.json) : Promise.resolve()));
  } else {
    ArakunWatch.addListener("command", (e) => void answer(e.id, e.json));
  }
}
