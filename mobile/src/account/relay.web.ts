// The link to a computer of the account through the relay, on the page.
// relay.js dials the page's own origin, and the browser sends the session
// cookie with the socket; the native app's header is not needed, nor
// possible, as a browser's WebSocket takes no headers.
import { createLink, type Link } from "../lib/link";
import type { SessionToken } from "./client";
import type { Computer } from "./picked";

/** The link to `computer`, through the relay that served this page. */
export function relayLink(computer: Computer, _base: string, _token: () => SessionToken | null, _wake?: unknown): Link {
  return createLink({ mode: "relay", machine: { label: computer.label, name: computer.name, pub: computer.pub } });
}
