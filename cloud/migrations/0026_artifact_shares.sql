-- Artifacts shared by link (src/artifact_shares.ts), and the requests for it.
-- Times are Unix seconds.

-- Requests for sharing artifacts, as cloud_access_requests is for cloud
-- environments: the same columns, read by the same code
-- (src/access_requests.ts). One row per account. The `artifacts` flag decides;
-- this row is the record of what was asked and decided.
CREATE TABLE artifact_access_requests (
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
CREATE INDEX artifact_access_requests_by_status ON artifact_access_requests (status, requested_at);

-- One row per shared artifact. The page itself is in the R2 bucket under `id`,
-- which is also the path of its link; this row says whose it is. No cascade
-- from accounts: the page in the bucket has to be removed with the row.
CREATE TABLE artifact_shares (
  -- 24 characters of lower-case base32: 120 random bits.
  id TEXT PRIMARY KEY CHECK (length(id) = 24),
  account_id INTEGER NOT NULL REFERENCES accounts (id),
  title TEXT NOT NULL CHECK (length(title) <= 200),
  -- Bytes of the page.
  size INTEGER NOT NULL,
  created_at INTEGER NOT NULL
);

-- An account's own list, newest first.
CREATE INDEX artifact_shares_by_account ON artifact_shares (account_id, created_at);
