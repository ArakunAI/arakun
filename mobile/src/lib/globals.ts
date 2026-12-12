// The page reaches the protocol (E2E, RELAY) through globals: protocol.ts
// installs them, and a test can put a fake in their place.

import type { E2eApi, RelayApi } from "./types";

export type {
  AccountMe,
  ActResult,
  BootResult,
  Dial,
  E2eApi,
  E2eHandshake,
  E2eSession,
  Machine,
  MachinesResult,
  RelayApi,
  RelayHandlers,
  RelayLink,
  TapRoute,
} from "./types";

// Read at use, not at import, so a test can set a fake on globalThis first.
export function lazy<T extends object>(name: string): T {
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
