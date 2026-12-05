// The encryption and the relay link, set up as the globals the code here
// reads (globals.ts). Each of the page's entries imports this first, before
// anything calls E2E or RELAY.
import { E2E } from "./e2e";
import { RELAY } from "./relay";

Object.assign(globalThis, { E2E, RELAY });
