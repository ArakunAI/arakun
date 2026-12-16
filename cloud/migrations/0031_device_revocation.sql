-- SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
-- When a device was revoked, in Unix seconds. A revoked device gets no key, may
-- not act and does not count toward the caps. Its row stays, so its keys still
-- name it. See POST /devices/<id>/revoke in src/teams.ts.
ALTER TABLE devices ADD COLUMN revoked_at INTEGER;
