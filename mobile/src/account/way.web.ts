// Which server served the page: the account host, an old relay host that
// moved, one that did not answer, or the computer's own (local), as the
// phone page asks (src/lib/start.ts). On the computer's own server a pairing
// code in the address (the QR link's `?p=&k=`) is traded first, once.
import { pair } from "../lib/pair";
import { detectWay, retryStart, setPairMessage, takePairCode } from "../lib/start";
import type { Way } from "./way";

export type { Way } from "./way";

let traded: Promise<void> | null = null;

export async function findWay(): Promise<Way> {
  const way = await detectWay();
  if (way !== "local") return way;
  if (!traded) {
    const { code, key } = takePairCode();
    traded = code ? pair(code, key).then((done) => setPairMessage(done.ok ? "" : done.error)) : Promise.resolve();
  }
  await traded;
  return "local";
}

export function retryWay(): void {
  retryStart();
}
