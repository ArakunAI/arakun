-- SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
-- Push subscriptions of the iOS and Android apps, so the Worker can tell a
-- phone about Teams activity while no computer of its owner is on. One per
-- signed-in app: it goes with the session, and with the account.
--
-- service and token name the phone at Apple or Google (`/push/v1/<service>/
-- <token>`, src/push.ts). p256dh and auth are the phone's Web Push keys,
-- base64url, which the Worker seals each notice to (RFC 8291). A token is
-- kept once: an app that signs in again takes its old row over.
CREATE TABLE phone_push (
  session_hash TEXT PRIMARY KEY REFERENCES sessions (token_hash) ON DELETE CASCADE,
  account_id INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
  service TEXT NOT NULL,
  token TEXT NOT NULL,
  p256dh TEXT NOT NULL,
  auth TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  UNIQUE (service, token)
);

-- A team's push reads its members' rows.
CREATE INDEX phone_push_by_account ON phone_push (account_id);
