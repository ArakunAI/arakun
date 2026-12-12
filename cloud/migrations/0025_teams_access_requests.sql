-- Requests for Teams, as cloud_access_requests is for cloud environments:
-- the same columns, read by the same code (src/access_requests.ts). Times are
-- Unix seconds.
--
-- One row per account. Access decides (TEAMS_ACCESS in src/util.ts: the
-- `teams` flag, or a team that took the account in); this row is the record
-- of what was asked and decided. A new request after a decline, or after
-- access was taken away, writes over the row.
--
-- The gh_* columns are what GitHub's public profile said about the account
-- when it asked, for the reviewer, and null when GitHub did not answer.
CREATE TABLE teams_access_requests (
  account_id INTEGER PRIMARY KEY REFERENCES accounts (id) ON DELETE CASCADE,
  status TEXT NOT NULL CHECK (status IN ('pending', 'granted', 'declined')),
  requested_at INTEGER NOT NULL,
  decided_at INTEGER,
  -- Who decided, as the operator wrote it: the admin door has no accounts.
  decided_by TEXT CHECK (length(decided_by) <= 100),
  -- Why the person asks, in their words.
  reason TEXT CHECK (length(reason) <= 500),
  gh_login TEXT NOT NULL,
  gh_created_at INTEGER,
  gh_public_repos INTEGER,
  gh_followers INTEGER,
  gh_following INTEGER,
  -- A pending request has no decision yet; a decided one has its time.
  CHECK ((status = 'pending') = (decided_at IS NULL))
);

-- The operator's list: one status, oldest first.
CREATE INDEX teams_access_requests_by_status ON teams_access_requests (status, requested_at);
