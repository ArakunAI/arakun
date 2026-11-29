-- SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
-- Widget submissions and their review (ARAKUN-491; cloud/src/widget_submit.ts
-- and the admin routes in cloud/src/widgets.ts).
--
-- `state` is where a version is in review: 'not_verified' (listed, not
-- reviewed yet, or listed by an operator without a signature), 'verified'
-- (reviewed and signed: `signature` is set) or 'rejected' (refused, with
-- `reason`; it leaves the index). Pulled is apart, in `pulled_reason`, as
-- before: a pulled version keeps its state.
--
-- A submitted version records who sent it: `submitted_by` is the account,
-- `author_login` the repository owner's GitHub login when it was sent and
-- `author_relation` how the account stands to it ('owner': the account's
-- GitHub identity owns the repository; 'member': a public member of the
-- organization that does). `tag` is the tag the author named, `sizes` JSON
-- of each file's size in bytes. An operator's listing leaves them null.
--
-- `reviewed_by` and `reviewed_at` are the operator who approved or rejected
-- it, and when; `pulled_by` and `pulled_at` the one who pulled it.
ALTER TABLE widget_versions ADD COLUMN state TEXT NOT NULL DEFAULT 'not_verified'
  CHECK (state IN ('not_verified', 'verified', 'rejected'));
ALTER TABLE widget_versions ADD COLUMN reason TEXT;
ALTER TABLE widget_versions ADD COLUMN submitted_by INTEGER;
ALTER TABLE widget_versions ADD COLUMN author_login TEXT;
ALTER TABLE widget_versions ADD COLUMN author_relation TEXT;
ALTER TABLE widget_versions ADD COLUMN tag TEXT;
ALTER TABLE widget_versions ADD COLUMN sizes TEXT;
ALTER TABLE widget_versions ADD COLUMN reviewed_by TEXT;
ALTER TABLE widget_versions ADD COLUMN reviewed_at INTEGER;
ALTER TABLE widget_versions ADD COLUMN pulled_by TEXT;
ALTER TABLE widget_versions ADD COLUMN pulled_at INTEGER;

UPDATE widget_versions SET state = 'verified' WHERE signature IS NOT NULL;

-- The review queue, oldest first, and an author's own versions.
CREATE INDEX widget_versions_state ON widget_versions (state, published_at);
CREATE INDEX widget_versions_submitted_by ON widget_versions (submitted_by);
