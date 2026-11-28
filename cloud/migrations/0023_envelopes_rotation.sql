-- 1 on the envelopes of the upload that made their epoch's key (a rotation,
-- or a team's first key). Any member's device may make that key, so a
-- recipient takes such an envelope from a member's device; any other
-- envelope only from an owner's or admin's. A rewrap that replaces one sets
-- it to 0.
ALTER TABLE envelopes ADD COLUMN rotation INTEGER NOT NULL DEFAULT 0;
