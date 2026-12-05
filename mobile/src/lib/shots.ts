// Photos picked on the phone, cut into pieces small enough for a relay frame;
// the computer saves each one as a pasted image. Reading the picture is the
// page's own (phone/src/lib/readShot.ts).

import { activeLink } from "./api";
import type { ClientMessage } from "./model";

export interface Shot {
  name: string;
  /** The JPEG as base64, without the data: prefix. */
  b64: string;
  /** A small data: URL for the chip. */
  thumb: string;
}

/** The relay's frames are small: each piece carries this much of the base64 at most. */
export const SHOT_PIECE = 160 * 1024;

/** Sends `shot` as upload `id` of `session`, in pieces. */
export function sendShot(shot: Shot, id: string, session: string, send: (m: ClientMessage) => void = (m) => activeLink()?.send(m)): void {
  const of = Math.max(1, Math.ceil(shot.b64.length / SHOT_PIECE));
  for (let i = 0; i < of; i++) {
    send({ type: "upload", session, upload: id, name: shot.name, part: i, of, data: shot.b64.slice(i * SHOT_PIECE, (i + 1) * SHOT_PIECE) });
  }
}
