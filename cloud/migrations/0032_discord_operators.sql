-- SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
-- The Discord accounts operators linked on the admin panel's Alerts page
-- (src/discord_bot.ts), one per operator. In D1 and not KV, so a link that is
-- removed stops at once.
--
-- discord_id  the Discord user ID, as text: it is above 2^53
-- name        the Discord name when it was linked, to show
-- email       the operator, as Cloudflare Access names them
CREATE TABLE discord_operators (
  discord_id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  email TEXT NOT NULL UNIQUE,
  linked_at INTEGER NOT NULL
);
