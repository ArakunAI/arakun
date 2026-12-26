// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// How many times common requests go to D1. Each query is a round trip from
// the Worker, so reads that do not need each other's answer go in one batch.
// The session check is one of each count: the tests run without its cache.
import { describe, expect, it } from "vitest";
import { api, expectJson, team } from "./clients";
import { as, call, countRoundTrips, signIn } from "./helpers";

describe("round trips to D1", () => {
  it("GET /me reads the flags and the notices together", async () => {
    const me = await signIn(7101, "counted");
    const seen = countRoundTrips();
    expect((await call("GET", "/me", as(me.session))).status).toBe(200);
    expect(seen.n).toBe(2);
  });

  it("a channel's history checks the team, the device and the channel together", async () => {
    const t = await team();
    const seen = countRoundTrips();
    await expectJson(api(t.owner.user, "GET", `/teams/${t.teamId}/channels/${t.channelId}/messages`, { device: t.owner.device }), 200);
    // The session, the checks, and the check again after the page is read.
    expect(seen.n).toBe(3);
  });

  it("a device's envelopes come with the checks", async () => {
    const t = await team();
    const seen = countRoundTrips();
    const got = await expectJson<unknown[]>(api(t.owner.user, "GET", `/teams/${t.teamId}/envelopes`, { device: t.owner.device }), 200);
    expect(got).toHaveLength(1);
    expect(seen.n).toBe(2);
  });

  it("the unread counts read the team and its channels together", async () => {
    const t = await team();
    const seen = countRoundTrips();
    await expectJson(api(t.owner.user, "GET", `/teams/${t.teamId}/unread`), 200);
    expect(seen.n).toBe(2);
  });
});
