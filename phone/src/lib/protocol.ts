// The protocol, shared with the Expo app in mobile/src/lib, set up as the
// globals the page reads (globals.ts). Each entry imports this first, before
// anything calls E2E or RELAY.
import { E2E } from "../../../mobile/src/lib/e2e";
import { RELAY } from "../../../mobile/src/lib/relay";

Object.assign(globalThis, { E2E, RELAY });
