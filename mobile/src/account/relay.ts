// The link to a computer of the account through the relay, on the native
// app. relay.js does the handshake and the channel, as on the page; only the
// socket differs. The page's goes to its own origin and the session cookie
// lets it in. Here the session goes in the Authorization header to the
// account host, never in the address.
import { AppState } from "react-native";

import { createLink, type Link, type Visibility, type WakeAnswer } from "../lib/link";
import { carriesSessions } from "./host";
import type { Computer } from "./picked";
import type { SessionToken } from "./client";

/**
 * The computer `label`'s socket on the relay at `base`, as the page named
 * `page`; null when the session may not go there. `wake=1`: opening it wakes
 * a cloud environment the person picked, but staying connected keeps it awake
 * no longer; a prompt or a start asks for a wake itself (`Link.wake`).
 */
export function socketAddress(base: string, label: string, page: string): string | null {
  if (!carriesSessions(base) || !/^[a-z2-7]{16}$/.test(label) || !/^[0-9a-f]{1,64}$/.test(page)) return null;
  const u = new URL(base);
  // Plain `ws` only ever reaches a relay run by hand (`wrangler dev`).
  const scheme = u.protocol === "https:" ? "wss:" : "ws:";
  return `${scheme}//${u.host}/machines/${label}/ws?page=${page}&wake=1`;
}

/** React Native's WebSocket, which takes headers as its third argument; the browser's takes none. */
type NativeWebSocket = new (url: string, protocols: string[] | undefined, options: { headers: Record<string, string> }) => WebSocket;

/** Opens sockets to the relay at `base` with the session `token()` gives at each try. */
export function dialWith(base: string, token: () => SessionToken | null, Socket: NativeWebSocket = WebSocket as unknown as NativeWebSocket) {
  return (label: string, page: string): WebSocket => {
    const url = socketAddress(base, label, page);
    const session = token();
    if (url && session) return new Socket(url, undefined, { headers: { Authorization: session.bearer } });
    // Nothing to let it in: it ends as one the relay turned down, once relay.js is listening.
    const shut = { binaryType: "", send() {}, close() {} } as unknown as WebSocket;
    setTimeout(() => shut.onclose?.({ code: 4401, reason: "" } as CloseEvent), 0);
    return shut;
  };
}

/** On screen while the app is active; coming back to it counts as coming back. */
export const appVisibility: Visibility = {
  visible: () => AppState.currentState === "active",
  watch(changed) {
    let was = AppState.currentState === "active";
    const sub = AppState.addEventListener("change", (s) => {
      const now = s === "active";
      if (now !== was) changed(now);
      was = now;
    });
    return () => sub.remove();
  },
};

/** The link to `computer`, through the relay at `base`; `wake` asks the account host to wake it. */
export function relayLink(computer: Computer, base: string, token: () => SessionToken | null, wake?: () => Promise<WakeAnswer>): Link {
  const machine = { label: computer.label, name: computer.name, pub: computer.pub };
  return createLink({ mode: "relay", machine, dial: dialWith(base, token), visibility: appVisibility, wake });
}
