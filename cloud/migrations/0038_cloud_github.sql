-- SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
-- The Arakun Cloud GitHub App as an account connected it in the setup of a
-- cloud environment (src/cloud_github_connect.ts). It only says that the step
-- is done: each request to GitHub is still checked on its own.
--
-- installation_id  the installation, once the account's own GitHub user was
--                  seen to have access to it
-- state_hash       SHA-256 of the one-time state in the install link, in hex;
--                  null once it came back
-- state_until      when that link stops working, in Unix seconds
CREATE TABLE cloud_github (
  account_id INTEGER PRIMARY KEY REFERENCES accounts (id) ON DELETE CASCADE,
  installation_id INTEGER,
  state_hash TEXT UNIQUE,
  state_until INTEGER
);
