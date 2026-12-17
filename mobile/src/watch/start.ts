// Starts the bridge to a paired watch on iOS and Android. index.ts loads it
// before anything else, so a command that woke the app is heard: on iOS as
// the module's `command` event, on Android as the headless task the module's
// listener service starts.
import { AppRegistry, Platform } from "react-native";

import { ArakunWatch, WATCH_TASK } from "../../modules/watch";
import { AccountClient } from "../account/client";
import { loadPicked, pickedComputer } from "../account/picked";
import { relayLink } from "../account/relay";
import { AccountSession } from "../account/session";
import { pickedComputerStore, secureSessionStore } from "../account/store";
import { type Bridge, createBridge } from "./bridge";

/** A link of the watch's own to the computer picked, as a notice's answer opens one (src/push/notices.ts). */
async function dialPicked() {
  const [session] = await Promise.all([AccountSession.open(new AccountClient(), secureSessionStore), loadPicked(pickedComputerStore)]);
  const computer = pickedComputer();
  if (!session.signedIn || !computer) return null;
  return { link: relayLink(computer, session.client.base, () => session.token), computer: computer.name || computer.label };
}

let bridge: Bridge | null = null;

function theBridge(): Bridge | null {
  const native = ArakunWatch;
  if (!native) return null;
  bridge ??= createBridge({ dial: dialPicked, post: (m) => native.post("entries" in m ? "session" : "snapshot", JSON.stringify(m)) });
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
