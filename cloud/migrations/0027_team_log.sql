-- The membership log of PROTOCOL.md: who is in a team and with which role, as
-- entries that devices of owners and admins sign. A team made before the log
-- has no rows here until an owner moves it onto the log.
--
-- body is the entry as the Worker checked it, rebuilt with only the
-- protocol's fields. hash is base64url of SHA-256 over the text it signs,
-- which the next entry's prev names. Entries are never changed or deleted;
-- the primary key keeps two entries from taking the same seq.
CREATE TABLE team_log (
  team_id TEXT NOT NULL REFERENCES teams (team_id) ON DELETE CASCADE,
  seq INTEGER NOT NULL,
  hash TEXT NOT NULL,
  body TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (team_id, seq)
);
