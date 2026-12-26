// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The envelope queries of src/teams.ts that the primary key (team, device,
// epoch) cannot answer must find their rows through an index: a team holds
// an envelope for every device and epoch, and they grow with each rotation.
import { env } from "cloudflare:test";
import { describe, expect, it } from "vitest";

async function plan(query: string, ...values: unknown[]): Promise<string> {
  const { results } = await env.DB.prepare(`EXPLAIN QUERY PLAN ${query}`)
    .bind(...values)
    .all<{ detail: string }>();
  return results.map((r) => r.detail).join("\n");
}

describe("envelope queries", () => {
  it("find when an epoch's key was made without reading the team's envelopes", async () => {
    const made = await plan(
      `SELECT e.body, e.rotation, (SELECT MIN(x.created_at) FROM envelopes x WHERE x.team_id = e.team_id AND x.epoch = e.epoch) AS made_at
       FROM envelopes e WHERE e.team_id = ? AND e.device_id = ? ORDER BY e.epoch`,
      "t",
      "d",
    );
    expect(made).toContain("USING COVERING INDEX envelopes_by_epoch (team_id=? AND epoch=?)");
  });

  it("list the epochs with a key by their range", async () => {
    const keyed = await plan("SELECT DISTINCT epoch FROM envelopes WHERE team_id = ? AND epoch BETWEEN ? AND ?", "t", 1, 2);
    expect(keyed).toContain("USING COVERING INDEX envelopes_by_epoch (team_id=? AND epoch>? AND epoch<?)");
  });

  it("find a device's envelopes without a scan", async () => {
    const gone = await plan("DELETE FROM envelopes WHERE device_id = ?", "d");
    expect(gone).toContain("INDEX envelopes_by_device (device_id=?)");
    expect(gone).not.toContain("SCAN");
  });
});
