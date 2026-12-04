// The page reaches the protocol (E2E, RELAY) and the drawing script
// (diagrams.js, still a plain script) through globals: main.tsx installs the
// first two from mobile/src/lib, which the Expo app shares, and a test can put a
// fake in their place.

import type { E2eApi, RelayApi } from "../../../mobile/src/lib/types";

export type {
  AccountMe,
  ActResult,
  BootResult,
  E2eApi,
  E2eHandshake,
  E2eSession,
  Machine,
  MachinesResult,
  RelayApi,
  RelayHandlers,
  RelayLink,
  TapRoute,
} from "../../../mobile/src/lib/types";

export interface DiagramsApi {
  /** The HTML card for a fenced block, or null when it is not a drawing. */
  render(lang: string, text: string): string | null;
}

// Read at use, not at import, so a test can set a fake on globalThis first.
function lazy<T extends object>(name: string): T {
  return new Proxy({} as T, {
    get(_, key) {
      const api = (globalThis as Record<string, unknown>)[name] as T | undefined;
      if (!api) throw new Error(`${name} is not loaded`);
      return api[key as keyof T];
    },
  });
}

export const RELAY = lazy<RelayApi>("RELAY");
export const E2E = lazy<E2eApi>("E2E");
export const DIAGRAMS = lazy<DiagramsApi>("Diagrams");
