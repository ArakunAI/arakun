// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// D1 read replicas for a Worker's requests: the cloud Worker's and the canvas
// Worker's. With read replication on, a D1 session sends its reads to the
// nearest replica and its writes to the primary, and each query in it sees
// what the ones before it saw or wrote. Without replication (the tests,
// `wrangler dev`, a database where it is off) a session is the primary, so
// nothing changes.
//
// A replica can be a moment behind the primary, so a read may miss a write
// that has just been made. Four things keep that from showing:
// - A request that is not a GET starts on the primary. Its writes go there
//   anyway, and the checks it makes before them (is this asset still used,
//   is this caller still an admin) must see every write, anyone's.
// - After such a request, its token is marked for KEEP_SECONDS in the Cache
//   API of the location that served it, where the client's next request
//   most likely lands, and the token's GETs start on the primary too while
//   the mark lasts. The apps send no bookmark, so this is what lets them
//   read what they wrote. A mark, not the write's bookmark: D1 does not say
//   how two bookmarks compare, so a slower request could put back an older
//   one over a newer.
// - A GET may send the `x-d1-bookmark` it was last answered with; its
//   session then starts at least that recent.
// - `primary` asks the primary itself, for a lookup whose miss must be sure,
//   such as the session check after a sign-in made the session.
//
// Durable Objects and cron jobs keep the plain binding: the primary.

import { hex, sha256 } from "./util";

/// The header a bookmark travels in, both ways.
export const BOOKMARK_HEADER = "x-d1-bookmark";

/// How long a token's GETs stay on the primary after its last write.
/// Replicas catch up in well under this.
const KEEP_SECONDS = 30;

/// A bookmark is hex groups joined by dashes. Anything else from a client is
/// ignored rather than handed to D1, which would fail the request with it.
const BOOKMARK = /^[0-9a-f]+(?:-[0-9a-f]+){1,15}$/i;

/// The methods that only read.
const READS = ["GET", "HEAD"];

/// The binding each session was opened on, for `primary`.
const primaries = new WeakMap<object, D1Database>();

export interface Replicas {
  /// The session, typed as the binding so every caller keeps taking a
  /// D1Database: it has prepare and batch, and no caller uses exec or dump.
  db: D1Database;
  /// Puts the session's bookmark on the answer, and marks the token when
  /// the request may have written.
  finish(request: Request, res: Response, ctx: { waitUntil(p: Promise<unknown>): void }): Response;
}

/// Opens the request's D1 session on `db`. `token` is the session token or
/// bearer the request carries, if any: the key a write's mark is kept by.
export async function openReplicas(request: Request, db: D1Database, token: string | null): Promise<Replicas> {
  const key = token ? keyFor(hex(await sha256(token))) : null;
  const reads = READS.includes(request.method);
  const sent = request.headers.get(BOOKMARK_HEADER);
  let start = "first-unconstrained";
  if (!reads || (key && (await marked(key)))) start = "first-primary";
  else if (sent && BOOKMARK.test(sent)) start = sent;
  const session = db.withSession(start);
  primaries.set(session, db);
  return {
    db: session as unknown as D1Database,
    finish(request, res, ctx) {
      // A GET's rare write (a session's daily renewal) needs no read after it.
      if (key && !READS.includes(request.method)) ctx.waitUntil(mark(key));
      const bookmark = session.getBookmark();
      // A 101 carries the socket, and its headers cannot change.
      if (!bookmark || res.status === 101) return res;
      const copy = new Response(res.body, res);
      copy.headers.set(BOOKMARK_HEADER, bookmark);
      return copy;
    },
  };
}

/// The primary for `db`, a session `openReplicas` opened or a plain binding:
/// for a read that must see every write already made.
export function primary(db: D1Database): D1Database {
  const binding = primaries.get(db);
  return binding ? (binding.withSession("first-primary") as unknown as D1Database) : db;
}

/// A name of our own under a reserved domain: it is never fetched, only a
/// key in this location's cache. The token's hash, never the token.
function keyFor(hash: string): string {
  return `https://d1-wrote.invalid/${hash}`;
}

async function marked(key: string): Promise<boolean> {
  try {
    return (await caches.default.match(key)) !== undefined;
  } catch {
    // A cache that fails costs only the read-your-writes; the request goes on.
    return false;
  }
}

async function mark(key: string): Promise<void> {
  try {
    await caches.default.put(key, new Response("1", { headers: { "Cache-Control": `max-age=${KEEP_SECONDS}` } }));
  } catch {
    // As in `marked`.
  }
}
