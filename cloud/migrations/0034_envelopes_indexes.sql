-- SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
-- Indexes for the envelope queries the primary key (team_id, device_id,
-- epoch) cannot answer (src/teams.ts). A team holds an envelope for every
-- device and epoch, so without them these read every envelope of the team,
-- or of every team.
--
-- by_epoch   when an epoch's key first reached the team (made_at, read once
--            for each envelope a device fetches), and which epochs have a key
-- by_device  a revoked device's envelopes, and those that go with a deleted
--            device
CREATE INDEX envelopes_by_epoch ON envelopes (team_id, epoch, created_at);
CREATE INDEX envelopes_by_device ON envelopes (device_id);
