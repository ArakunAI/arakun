-- SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
-- The hosts each cloud machine reached (src/cloud_egress.ts), one row per
-- machine, day and host, kept 30 days and gone with the machine.
--
-- day   the day in UTC, as days since 1970
-- host  the name only: no path, no count and no time
CREATE TABLE cloud_hosts (
  label TEXT NOT NULL,
  day INTEGER NOT NULL,
  host TEXT NOT NULL,
  PRIMARY KEY (label, day, host)
) WITHOUT ROWID;
CREATE INDEX cloud_hosts_day ON cloud_hosts (day);
