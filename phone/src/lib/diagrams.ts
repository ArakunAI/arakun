// The drawing script (diagrams.js, still a plain script the page loads), read
// through a global like the protocol, so a test can put a fake in its place.

import { lazy } from "../../../mobile/src/lib/globals";

export interface DiagramsApi {
  /** The HTML card for a fenced block, or null when it is not a drawing. */
  render(lang: string, text: string): string | null;
}

export const DIAGRAMS = lazy<DiagramsApi>("Diagrams");
