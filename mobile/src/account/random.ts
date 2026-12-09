// `crypto.getRandomValues` where the engine has none (Hermes), from the
// system's generator through expo-crypto. e2e.js, relay.js and @noble ask
// the global for it. An engine that has its own keeps it.
import { getRandomValues } from "expo-crypto";

const g = globalThis as { crypto?: Partial<Crypto> };
if (typeof g.crypto?.getRandomValues !== "function") {
  const fill = <T extends ArrayBufferView | null>(array: T): T => getRandomValues(array as never) as T;
  if (g.crypto) g.crypto.getRandomValues = fill as Crypto["getRandomValues"];
  else g.crypto = { getRandomValues: fill as Crypto["getRandomValues"] };
}
