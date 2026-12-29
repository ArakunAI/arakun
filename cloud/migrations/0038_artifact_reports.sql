-- Reports about a shared artifact (src/artifact_reports.ts), for a person at
-- Arakun to decide. `closed_at` is set once they did. Who reported is not
-- known: a report needs no sign-in, and no address is kept. The rows go with
-- the share, however it is removed. Times are Unix seconds.
CREATE TABLE artifact_reports (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  share_id TEXT NOT NULL REFERENCES artifact_shares (id) ON DELETE CASCADE,
  reason TEXT NOT NULL,
  -- What the person added, in their words.
  note TEXT CHECK (length(note) <= 500),
  created_at INTEGER NOT NULL,
  closed_at INTEGER,
  closed_by TEXT
);
CREATE INDEX artifact_reports_by_share ON artifact_reports (share_id, closed_at);
CREATE INDEX artifact_reports_open ON artifact_reports (closed_at, created_at);
