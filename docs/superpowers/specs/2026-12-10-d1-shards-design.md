# D1 shards for the cloud and canvas Workers

## Why

Each D1 database runs one query at a time (throughput is about 1 / query time), holds
at most 10 GB, and has one primary for every write. The cloud Worker puts sign-in, the
relay, Teams, cloud machines and Linear in `prod-arakun-cloud`; the canvas Worker puts
every canvas's index in `arakun-canvas-db`. Read replicas (#2288) spread the reads, but
writes and storage still land on one primary per Worker. The parts that grow with use
are Teams (envelopes, the team log, channels) and the canvas index (pages, frames,
versions); sign-in and the relay grow with accounts, much more slowly.

The admin panel reads through the cloud Worker and the artifacts Worker uses only R2,
so neither has a database of its own to shard.

## Decision

Split each Worker's data in two:

- **The directory**: one database, as today, for what is looked up across tenants:
  accounts, identities, sessions, flags, devices, machines, cloud machines, Linear,
  invites by login, access requests, notices, widgets, artifact shares, the admin log.
  It also gets the routing tables: `team_shards (team_id, shard)` and
  `workspace_shards (workspace_id, shard)`, and the cross-tenant indexes
  `account_teams (account_id, team_id)` and `account_canvases (account_id, canvas_id,
  role)`.
- **Shards**: a fixed list of D1 databases (bound as `SHARD_0` … `SHARD_n`), each with
  the whole tenant schema. A Teams shard holds a team's `teams`, `members`, `pending`,
  `invite_refusals`, `channels`, `envelopes` and `team_log` rows; a canvas shard holds
  a workspace's `workspaces`, `canvases`, `permissions` and everything under a canvas.
  A tenant lives on exactly one shard.

A new tenant is placed on the open shard with the fewest tenants and stays there; the
directory row is written first, so a tenant without one does not exist. Adding a shard is
a new database, a binding and a deploy; shards that are full are closed to new tenants.
Moving a tenant between shards is out of scope.

### Routing

`shardFor(env, tenant)` reads the directory row (replica, then primary on a miss,
as `session()` does), keeps it in the Cache API for a day (placement never changes), and
returns the shard's binding opened as a replica session with its own bookmark key
(`d1_replicas.ts` already keys bookmarks per database). The Channel and Events objects
are per team, so they look up their shard once and keep it in memory.

### What crosses the line

SQLite cannot join across databases or keep foreign keys across them, so:

- `members → users`, `envelopes → devices`, `pending → users` lose their foreign keys.
  Deleting an account or a device fans out to the shards of the account's teams (from
  `account_teams`) in the same request, and a daily cron removes rows whose device or
  account is gone.
- Queries that joined team tables with `sessions` or `users` become two reads: the
  directory answers "this session stands" (#1852's `standing`), then the shard answers
  the team part. #1852 lands first so these sites are already in one place.
- "My teams" and "canvases shared with me" read the directory index, then each shard
  holding one of them, in parallel. `account_teams` and `account_canvases` are written
  in the same request as the shard row, directory first; the daily cron repairs a pair
  left half-written.

### Migrations

`migrations/` splits into `migrations/directory/` and `migrations/shard/` (applied
migrations are not edited: the split starts from new files that create the current
schema, and the old folder stays as the directory's history). `scripts/migrate.mjs`
applies the shard folder to every database in the shard list, and CI fails a deploy
when any shard is behind.

### Moving today's data

Shard 0 is a new database. A script copies each team and canvas workspace into it and
writes their directory rows; the Workers read the directory row when there is one and the
old tables when not, so the copy runs while the service is up. Once every tenant has a
row, a later PR drops the old tables from the directory.

## Alternatives

- **Harden one database** (replication in the deploy scripts, retries, indexes, alerts):
  cheaper, but writes and the 10 GB still meet on one primary. Its parts (retries,
  index checks, metrics) are still worth doing and apply to each shard.
- **One database per tenant**: no routing table, but thousands of databases to
  migrate and a binding per tenant (bindings are static, about 5,000 per Worker), so
  queries would go over the HTTP API.
- **The tenant's Durable Object as its database**: Teams already has an Events object
  per team; its SQLite could hold the team's rows. Scales furthest, but the admin panel
  and cross-team queries lose SQL over the data, and it is a rewrite of `teams.ts`.

## Risks

- A request now makes a directory read before the shard read; the placement cache
  makes this a Cache API hit after the first.
- Half-written pairs between the directory and a shard: directory first, cron repair.
- Shard migrations out of step: the deploy check.
- Account moves (#2070) copy N+1 databases; `migrate-account.mjs` reads the shard
  list from the config.
