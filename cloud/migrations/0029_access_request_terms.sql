-- SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
-- The version of the terms an account agreed to when it asked, as the app
-- sent it (`CLOUD_TERMS` in src/access_requests.ts). Only cloud environments
-- have terms so far; the other tables get the column too, so the three keep
-- the same columns and the same code reads them.
--
-- Null for a request made before there were terms: that account agreed to
-- nothing. A new request writes over the row, and the version with it.
ALTER TABLE cloud_access_requests ADD COLUMN terms_version TEXT CHECK (length(terms_version) <= 20);
ALTER TABLE teams_access_requests ADD COLUMN terms_version TEXT CHECK (length(terms_version) <= 20);
ALTER TABLE artifact_access_requests ADD COLUMN terms_version TEXT CHECK (length(terms_version) <= 20);
