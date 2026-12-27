-- SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
-- An account's keychain (src/keychain.ts): the secrets it saved for its
-- agents, sealed by its own devices. The Worker has no key to any of it.
--
-- revision    counts the saves. A save names the next one, so two devices
--             cannot overwrite each other
-- generation  counts the keychain keys. A new one leaves out a removed device
-- sealed      the secrets, their names and hosts and the list of approved
--             devices, in base64url
-- recovery    the keychain key, sealed to the recovery code
-- write_id    a random mark of the last save, so the rest of its batch
--             knows that it was this save that went through
CREATE TABLE keychains (
  account_id INTEGER PRIMARY KEY REFERENCES accounts (id) ON DELETE CASCADE,
  revision INTEGER NOT NULL,
  generation INTEGER NOT NULL,
  sealed TEXT NOT NULL,
  recovery TEXT NOT NULL,
  write_id TEXT NOT NULL,
  updated_at INTEGER NOT NULL
);

-- id        the first 128 bits of SHA-256 over both public keys, in hex
-- envelope  the keychain key sealed to this device by the one that approved
--           it, or null while it waits
CREATE TABLE keychain_devices (
  account_id INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
  id TEXT NOT NULL,
  sig_pub TEXT NOT NULL,
  enc_pub TEXT NOT NULL,
  name TEXT NOT NULL,
  envelope TEXT,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (account_id, id)
) WITHOUT ROWID;
