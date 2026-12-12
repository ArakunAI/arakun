-- SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
-- The clock of a cloud machine's snapshot, for the daily check that warns its
-- owner before Cloudflare removes it (src/cloud_disk.ts). Cloudflare keeps a
-- snapshot 30 days after it was made or last restored; the machine's object
-- writes here when it takes one, restores one or loses one.
--
-- disk_at      when the snapshot was taken or last restored, Unix seconds, or
--              NULL when there is none to wake from
-- disk_notice  what the owner was told about that snapshot: 0 nothing, 1 the
--              week's notice, 2 the day's
-- disk_synced  0 until disk_at was read from the object once: machines made
--              before this column, and new ones before their first snapshot
ALTER TABLE cloud_machines ADD COLUMN disk_at INTEGER;
ALTER TABLE cloud_machines ADD COLUMN disk_notice INTEGER NOT NULL DEFAULT 0;
ALTER TABLE cloud_machines ADD COLUMN disk_synced INTEGER NOT NULL DEFAULT 0;
CREATE INDEX cloud_machines_by_disk ON cloud_machines (disk_at) WHERE disk_at IS NOT NULL;
