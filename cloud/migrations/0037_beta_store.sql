-- SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
-- What the store knows of an admitted beta tester (src/stores/).
--
-- store_ref     the store's own ID of the tester, which removing them needs;
--               null when they were added by hand
-- invited_at    when the store last took the tester or sent the invite again,
--               in Unix seconds; null when the store was not asked
-- invite_error  why the last invite failed; null once one is sent
ALTER TABLE beta_signups ADD COLUMN store_ref TEXT;
ALTER TABLE beta_signups ADD COLUMN invited_at INTEGER;
ALTER TABLE beta_signups ADD COLUMN invite_error TEXT CHECK (length(invite_error) <= 500);
