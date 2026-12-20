# Canvas backend

The design canvases of the Canvas tab and `arakun canvas` (`docs/canvas.md`), at
`canvas.arakun.ai`. Its old name, `canvas.arakun.dev`, keeps serving the API, the assets and
the socket for apps from before the move; a page or link there (a `GET` no route takes)
answers 301 to the same path on `canvas.arakun.ai`. A Cloudflare Worker with:

- **D1** (`arakun-canvas-db`): the index and control plane. Workspaces, canvases with
  counts, pages, the frame index (geometry, size, no HTML), components and their
  instances, tokens with themes, guidelines, decisions, snapshot metadata, assets,
  permissions and the allowlist.
- **A Durable Object per canvas** (`CanvasDO`): the live state in its own SQLite (frames'
  HTML or scene source, pages, components, tokens, guidelines, decisions). It applies
  operations in order and numbers them (seq), sends them to every connected WebSocket
  (hibernation API), relays presence, and writes the index back to D1 a second after a
  burst of edits.
- **R2** (`arakun-canvas-assets`): images and fonts, content-addressed by SHA-256, and
  gzipped snapshots under `versions/`.

The DO is the source of truth for a canvas's contents and D1 is a copy for lists and
lookups, because edits arrive many per second and need one order.

## Layout

```
src/index.ts       Worker: routes, auth, permissions, rate limits
src/canvas-do.ts   the Durable Object
src/ops.ts         the operations (zod schemas) and their errors
src/model.ts       what each op does, over a Store; MemoryStore for clients
src/sql-store.ts   the Store over the DO's SQLite (marks rows dirty for the flush)
src/flush.ts       DO → D1 index writeback
src/protocol.ts    the WebSocket messages
src/auth.ts        session verifiers (the cloud Worker in production, fixed tokens in dev)
src/assets.ts      upload, dedupe and serving of R2 assets
src/bundle.ts      the import format; src/doop.ts turns a Doop export into it
src/db/schema.ts   D1 schema (Drizzle); migrations/ is generated from it
test/              Vitest in the Workers runtime
```

## API

Every route but `GET /assets/…` needs `Authorization: Bearer <Arakun session>` from an
account with the `canvas` flag or on the allowlist (see [Who gets in](#who-gets-in)). JSON
in and out, compact. Errors are `{"error":{"code","message",…}}`.

| Route                                                                 | What it does                                                                                                    |
| --------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------- |
| `GET /canvases`                                                       | canvases the caller has a role on: id, name, frames, pages, bytes, seq, role                                    |
| `POST /canvases` `{name, id?}`                                        | create one (with a first page); answers its state                                                               |
| `GET /canvases/:id`                                                   | seq, pages, frame index, components, tokens, themes, guidelines, decisions, web fonts                           |
| `DELETE /canvases/:id`                                                | owner only; deletes it for good after a last snapshot (see below)                                               |
| `GET /canvases/:id/frames?ids=a,b,…`                                  | up to 100 frames' sources at once: `{frames:[{id, kind, rev, source}]}`; unknown ids are left out               |
| `GET /canvases/:id/components/:idOrName`                              | a component with its source, signature, description, usage, code and frame                                      |
| `GET /canvases/:id/brief`                                             | every guideline and decision with its body                                                                      |
| `POST /canvases/:id/ops` `{client?, base?, ops:[…]}`                  | apply a batch atomically; `{seq, results:[{seq, id?}]}`; errors below                                           |
| `GET /canvases/:id/ops?since=N`                                       | the ops after N, or `{reset:true}` when they are gone                                                           |
| `GET /canvases/:id/ws[?client=C&since=N]`                             | WebSocket, see `src/protocol.ts`                                                                                |
| `GET /canvases/:id/versions`                                          | its snapshots, newest first: `{versions:[{id, seq, label, bytes, createdAt, createdBy}]}`                       |
| `POST /canvases/:id/versions` `{label?}`                              | snapshot the whole canvas to R2; no body for no label                                                           |
| `GET /canvases/:id/access`                                            | owner only: who has a role: `{access:[{account, role, createdAt}]}`                                             |
| `PUT /canvases/:id/access` `{account, role}`                          | owner only: give a GitHub id `editor` or `viewer` (or change it); 409 `not_allowed` if not let in               |
| `DELETE /canvases/:id/access/:account`                                | owner only: take that account's role away; 409 `last_owner` for the only owner                                  |
| `GET /frames/:id[?canvas=C][&raw=1]`                                  | a frame with its source; `raw=1` answers only the HTML; 409 `ambiguous` in several canvases                     |
| `GET /frames/:id?at=SEQ[&canvas=C][&raw=1]`                           | the frame as it was at that seq, with `at` and the `version` it was rebuilt from; see [History](#history)       |
| `POST /assets[?name=N]`                                               | upload the body with its `Content-Type`; `{hash, path, url, type, bytes, deduped}`                              |
| `GET /assets/:sha256[.ext]`                                           | the file; no session, immutable                                                                                 |
| `DELETE /assets/:sha256[.ext]`                                        | the uploader only; 409 `in_use` while any canvas mentions the hash (names only yours, `others` counts the rest) |
| `POST /import` `{bundle, replace?}` / `{append: id, bundle:{frames}}` | load a canvas (see `src/bundle.ts`); at most 32 MiB and 2000 frames a request                                   |

`POST /canvases/:id/ops` answers 409 on a conflict, 404 when an op names a frame, page or
component that is not there, 410 while the canvas is being deleted and 422 for any other
bad op, each with the op's `index`. A frame id is unique only within its canvas: without
`?canvas=`, `GET /frames/:id` answers 409 `ambiguous`, with the canvases, when the caller
has it in more than one. A bigger import goes in `append` parts.

### Sharing

Only the owner shares. `PUT /canvases/:id/access` takes the account's GitHub id (number or
numeric string; the account Worker has no lookup by login) and `editor` or `viewer`. Owners are
not made or demoted through the API. The account must already be let in: a row in this
backend's allowlist, or the `canvas` flag, which only the account Worker knows, so the route
checks the allowlist and answers 409 `not_allowed` when it is missing. Changing the role of an
account that already has one skips that check. A canvas always keeps one owner.

### Deleting

`DELETE /canvases/:id` is a hard delete, not a soft one: the Worker first writes a snapshot
to R2 (`versions/<id>/<seq>-<vid>.json.gz`, labelled `deleted`, with its row in `versions`),
then wipes the DO's storage, closes its sockets (they get `{t:"deleted"}` and code 4404)
and removes the canvas's D1 rows and permissions. The snapshot is never removed
automatically, so a canvas deleted by mistake can be rebuilt by hand from it. The id is
free again afterwards.

`DELETE /assets/:sha256` looks for the hash in every canvas (frames, components, tokens and
web fonts) and refuses while one uses it. Snapshots are not searched.

### History

`GET /frames/:id?at=SEQ` rebuilds the frame as it was at that seq, in the Worker: it takes the
latest version at or before SEQ (or, with none, the empty canvas, when the op log goes back to
seq 1), asks the Durable Object only for the ops after it up to SEQ, and replays them with
`model.applyOp`. It counts against the ops rate limit.

- 400 `future`: SEQ is after the canvas's seq.
- 404: the frame did not exist at SEQ. The index has only the frames there now, so a frame
  deleted since needs `?canvas=`.
- 410 `history_gone`: an op between the version and SEQ is no longer kept (the log keeps the
  last 1000; an import empties it, so a range that crosses the import is gone), the version's
  snapshot is missing from R2, or the snapshot is from another generation. A version taken
  later makes the seqs after it readable again.
- 413 `too_large`: the version is over 2 MiB gzipped.

Each life of a canvas id has a generation, kept in the Durable Object and in every snapshot.
A deleted canvas's versions keep their rows and snapshots, and a canvas made again under its id
neither lists them (they predate it) nor rebuilds from them (another generation). Snapshots from
before generations have none and are never rebuilt from. Versions are taken only by
`POST /canvases/:id/versions` and before a delete, not on a timer; once a delete has started,
no other snapshot is taken.

### Operations

`create_frame`, `set_html`, `patch_html` (`edits: [{find, replace}]`, applied in order;
each find must occur exactly once or nothing changes), `move`, `resize`, `set_page`,
`set_z`, `set_name`, `lock`, `delete`; `create_page`, `rename_page`, `reorder_pages`,
`delete_page`; `upsert_component`, `delete_component`, `insert_instance`; `set_tokens`,
`set_guideline`, `save_decision`; `create_scene_frame`, `set_scene` (Rhai source). The
schemas are in `src/ops.ts`.

A batch is one transaction. Each op gets the next seq and goes out normalized (generated
ids, z and positions filled in), so a client that replays them with `model.applyOp` gets the
server's state. A `patch_html` sent with a `base` seq is refused with `conflict` (and the
frame's current HTML and rev) when another client changed that frame after `base`; the
client redoes its edits on that HTML. Edits from the same client never conflict with each
other, nor do earlier ops in the same batch; a sender without a `client` id has only its
batch as its own. An op without `base` only needs its finds to match.

`lock` guards against slips, as in other design tools: the app does not drag or resize a
locked frame. The backend does not refuse ops on it, so an agent or `arakun canvas` that
means to change one still can.

## Who gets in

Every route but `GET /assets/…` needs `Authorization: Bearer <Arakun session>`, the
session the app keeps from signing in to the cloud Worker. In production the Worker
checks it with the cloud Worker's `GET /me`, through the `ACCOUNT` service binding.
Being signed in is not enough. An account the operator blocked (`/me` says
`blocked: true`) is refused with 403 `blocked`; any other gets in only with one of

- the `canvas` flag on the cloud Worker, which an operator grants like any other
  (`PUT /admin/users/<account_id>/flags/canvas`, or the admin panel; see "Granting
  flags" in `../README.md`), or
- a row in this backend's `allowlist` table:

  ```sh
  npx cf d1 query 3e93f7c0-219b-412b-85c5-e9c4f53f5bd5 \
    --sql "INSERT INTO allowlist (account_id, note, created_at) VALUES ('<account_id>', '<who>', unixepoch() * 1000)"
  ```

Neither is in the code. Then the account needs a role on each canvas (`permissions`;
whoever creates a canvas owns it).

Outside production, without `ACCOUNT_ORIGIN`, `DEV_TOKENS="token:account,…"` maps fixed
tokens to accounts (`token:account:canvas` gives that account the flag). Production
never reads it.

## Run it locally

```sh
cd cloud/canvas
npm ci
echo 'DEV_TOKENS=dev-local:1' > .dev.vars        # not committed
npm run db:migrate                               # D1 migrations into .cloudflare/state
npx cf d1 raw 00000000-0000-4000-8000-000000000000 --local \
  --sql "INSERT INTO allowlist (account_id, created_at) VALUES ('1', 0)"
npm run dev                                      # http://localhost:8790
curl -H 'authorization: Bearer dev-local' localhost:8790/canvases
```

`ARAKUN_CANVAS_URL=http://localhost:8790` and `ARAKUN_CANVAS_SESSION_FILE` (a file
holding `dev-local`) point `arakun canvas` and the Canvas tab at it.

## Check

```sh
npm run check      # biome and tsc
npm test           # vitest in the Workers runtime
```

## Deploy

`npm run deploy` deploys `--mode prod` by hand with `cf`, Cloudflare's CLI; the cloud deploy workflow does
not deploy this Worker. It needs no secret: sessions are checked by the cloud Worker.
Apply new migrations first:

```sh
npx cf d1 migrations apply 3e93f7c0-219b-412b-85c5-e9c4f53f5bd5 --dir migrations
```
