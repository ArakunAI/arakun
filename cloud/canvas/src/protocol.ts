// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
/**
 * The WebSocket protocol between a client and a canvas's Durable Object. JSON text frames,
 * one message each. "ping" is answered "pong" without waking the DO.
 *
 * Client → server
 *   {t:"ops", req?, client?, base?, ops:[…]}    apply a batch atomically (like POST …/ops)
 *   {t:"presence", cursor?, page?, selection?}  where this client is; relayed to the others
 *   {t:"sync", since}                            resend the ops after `since` (or a reset)
 *
 * Server → client
 *   {t:"hello", peer, seq, peers:[…]}            on connect: your peer id, the canvas seq, who is here
 *   {t:"ops", ops:[{seq, at, client, account, op}]}  every applied batch, to everyone, in seq order
 *   {t:"ack", req, seq, results:[{seq, id?}]}    to the sender of a batch that applied
 *   {t:"reject", req, error:{code, message, index, …}}  to the sender of a batch that did not
 *   {t:"presence", peer, account, client, cursor, page, selection}
 *   {t:"leave", peer}
 *   {t:"reset", seq}                             state changed wholesale (import): refetch
 *   {t:"deleted"}                                the canvas was deleted; the socket closes (4404)
 */
import type { Op, OpErrorCode } from "./ops";

/** An applied op as clients replay it: model.applyOp with {seq, client, account, now: at}. */
export interface NumberedOp {
  seq: number;
  at: number;
  client: string | null;
  account: string | null;
  op: Op;
}

export interface OpFailure {
  code: OpErrorCode | "forbidden";
  message: string;
  /** Which op of the batch failed. */
  index?: number;
  /** Which edit of a patch_html (or insert_instance anchor) did not match once. */
  edit?: number;
  frame?: string;
  page?: string;
  component?: string;
  /** On conflict: the frame's current rev and HTML, to redo the edits on. */
  rev?: number;
  html?: string;
}

export type SubmitResult =
  | { ok: true; seq: number; results: { seq: number; id?: string }[] }
  | { ok: false; error: OpFailure };

export interface Cursor {
  x: number;
  y: number;
}

/** What the DO keeps per socket; survives hibernation as the socket's attachment. */
export interface Peer {
  peer: string;
  account: string;
  role: "owner" | "editor" | "viewer";
  client: string | null;
  cursor: Cursor | null;
  page: string | null;
  selection: string[];
}

export const peerView = (p: Peer) => ({
  peer: p.peer,
  account: p.account,
  client: p.client,
  cursor: p.cursor,
  page: p.page,
  selection: p.selection,
});
