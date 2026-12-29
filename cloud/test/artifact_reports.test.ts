// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Reporting a shared artifact, and the operator's list of what was reported.
// The posts in Discord are in discord_alerts.test.ts and discord_actions.test.ts.
import { env } from "cloudflare:test";
import { beforeEach, describe, expect, it } from "vitest";
import { MAX_NOTE } from "../src/artifact_reports";
import { ADMIN, as, call, freshIp, signIn } from "./helpers";

const ORIGIN = "http://localhost:8789";

interface Listed {
  reports: Record<string, unknown>[];
  open: number;
}

let me: Awaited<ReturnType<typeof signIn>>;

async function share(title: string): Promise<string> {
  const res = await call("POST", `/artifacts/shares?title=${title}`, { ...as(me.session), "Content-Type": "text/html" }, "<h1>Hello</h1>");
  expect(res.status).toBe(201);
  return (await res.json<{ id: string }>()).id;
}

function report(body: unknown, ip = freshIp()): Promise<Response> {
  return call("POST", "/artifacts/report", { "CF-Connecting-IP": ip, "Content-Type": "application/json" }, JSON.stringify(body));
}

const listed = async () => (await call("GET", "/admin/artifacts/reports", ADMIN)).json<Listed>();

beforeEach(async () => {
  me = await signIn(5101, "maker");
  await call("PUT", `/admin/users/${me.account_id}/flags/artifacts`, ADMIN);
});

describe("POST /artifacts/report", () => {
  it("needs no sign-in, and shows the operator that artifact and no other", async () => {
    const id = await share("Reported");
    await share("Private");
    expect(await listed()).toEqual({ reports: [], open: 0 });
    expect((await report({ id, reason: "other", note: "  It asks for my password \n" })).status).toBe(202);
    expect((await report({ id, reason: "harmful" })).status).toBe(202);
    const { reports, open } = await listed();
    expect(open).toBe(2);
    expect(reports).toMatchObject([
      { share_id: id, reason: "harmful", note: null },
      { share_id: id, reason: "other", note: "It asks for my password", closed_at: null, closed_by: null, title: "Reported", url: `${ORIGIN}/${id}`, account_id: me.account_id, login: "maker" },
    ]);
  });

  it("refuses what it cannot keep", async () => {
    const id = await share("Hello");
    expect((await report({ id: "a".repeat(24), reason: "harmful" })).status).toBe(404);
    expect((await report({ id: "short", reason: "harmful" })).status).toBe(404);
    for (const body of [{ id, reason: "spite" }, { id, reason: "toString" }, { id }, { id, reason: "other", note: 1 }, { id, reason: "other", note: "x".repeat(MAX_NOTE + 1) }, []]) {
      expect((await report(body)).status, JSON.stringify(body)).toBe(400);
    }
    expect((await report({ id, reason: "other", note: "é".repeat(MAX_NOTE) })).status).toBe(202);
    expect((await call("GET", "/artifacts/report")).status).toBe(404);
  });

  it("is limited for each address", async () => {
    const id = await share("Hello");
    const ip = freshIp();
    const statuses: number[] = [];
    for (let i = 0; i < 6; i++) statuses.push((await report({ id, reason: "copied" }, ip)).status);
    expect(statuses).toEqual([202, 202, 202, 202, 202, 429]);
  });
});

describe("the operator's side", () => {
  it("is behind the admin door", async () => {
    expect((await call("GET", "/admin/artifacts/reports")).status).toBe(401);
    expect((await call("PUT", `/admin/artifacts/shares/${"a".repeat(24)}/reports/close`)).status).toBe(401);
  });

  it("closes every open report of one artifact, once", async () => {
    const [one, two] = [await share("One"), await share("Two")];
    for (const id of [one, one, two]) await report({ id, reason: "copied" });
    const close = () => call("PUT", `/admin/artifacts/shares/${one}/reports/close`, { ...ADMIN, "X-Arakun-Operator-Email": "ops@example.com" });
    expect((await close()).status).toBe(204);
    expect((await close()).status).toBe(404);
    const { reports, open } = await listed();
    expect(open).toBe(1);
    expect(reports.map((r) => [r["title"], r["closed_by"]])).toEqual([
      ["Two", null],
      ["One", "ops@example.com"],
      ["One", "ops@example.com"],
    ]);
    const log = await env.DB.prepare("SELECT action, account_id, detail FROM admin_log ORDER BY id DESC").first();
    expect(log).toEqual({ action: "artifacts.report.close", account_id: me.account_id, detail: JSON.stringify({ share_id: one, reports: 2 }) });
  });

  it("loses the reports of an artifact that is removed, by an operator or its owner", async () => {
    const [one, two] = [await share("One"), await share("Two")];
    for (const id of [one, two]) await report({ id, reason: "copied" });
    expect((await call("DELETE", `/admin/artifacts/shares/${one}`, ADMIN)).status).toBe(204);
    expect((await listed()).open).toBe(1);
    expect((await call("DELETE", `/artifacts/shares/${two}`, as(me.session))).status).toBe(204);
    expect(await listed()).toEqual({ reports: [], open: 0 });
  });
});
