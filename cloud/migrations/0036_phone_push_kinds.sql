-- SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
-- Which notices an app takes from the Worker, as a JSON list: "teams",
-- "keychain". An app that did not say takes Teams notices only, so none gets
-- a kind it cannot read.
ALTER TABLE phone_push ADD COLUMN kinds TEXT NOT NULL DEFAULT '["teams"]';
