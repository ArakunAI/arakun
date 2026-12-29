// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { createExecutionContext, createScheduledController, env, waitOnExecutionContext } from "cloudflare:test";
import { beforeEach, describe, expect, it } from "vitest";
import { CLOUD_TERMS } from "../src/access_requests";
import { watchCloud, type CloudFacts } from "../src/alerts";
import { DAILY } from "../src/crons";
import worker from "../src/index";
import { ADMIN, as, call, discordHook, freshIp, github, pushover, shown, signIn, webhook } from "./helpers";

const NOW = Date.UTC(2026, 11, 22, 12);
const DAY = 86_400;
const ON = { access: true, beta: true, widgets: true, artifacts: true, cloud: true, reminder: true };
/// The state without a bot.
const BARE = { channel: null, bot: null, operators: [] };
const panel = { ...env, ADMIN_URL: "https://admin.example/" } as typeof env;

/// Calls the Worker and waits for what it does after the answer.
async function send(method: string, path: string, headers: Record<string, string>, body?: unknown, extra: Partial<Cloudflare.Env> = {}): Promise<Response> {
  const ctx = createExecutionContext();
  const init = { method, headers: { "Content-Type": "application/json", ...headers }, body: body === undefined ? undefined : JSON.stringify(body) };
  const res = await worker.fetch(new Request(`https://teams.test${path}`, init), { ...panel, ...extra }, ctx);
  await waitOnExecutionContext(ctx);
  return res;
}

const admin = (method: string, path: string, body?: unknown) => send(method, `/admin/alerts${path}`, ADMIN, body);
const connect = (url = discordHook.url) => admin("PUT", "/webhook", { url });
const state = async () => (await admin("GET", "")).json();
const titles = () => discordHook.posts.map((p) => shown(p).text.split("\n")[0]!.replace("### ", ""));

beforeEach(async () => {
  await env.DB.batch(["widget_versions", "widgets", "widget_reports"].map((t) => env.DB.prepare(`DELETE FROM ${t}`)));
});

describe("connecting a webhook", () => {
  it("names it, never answers with its URL, and is logged without it", async () => {
    expect(await state()).toEqual({ ...BARE, webhook: null, failed: null, kinds: ON });
    const res = await connect();
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ ...BARE, webhook: { name: "Arakun alerts" }, failed: null, kinds: ON });
    expect(await state()).toEqual({ ...BARE, webhook: { name: "Arakun alerts" }, failed: null, kinds: ON });
    expect(discordHook.posts).toHaveLength(0);

    expect((await admin("DELETE", "/webhook")).status).toBe(204);
    expect(await state()).toMatchObject({ webhook: null });
    const log = await (await call("GET", "/admin/log", ADMIN)).text();
    expect(log).toContain("alerts.connect");
    expect(log).toContain("alerts.disconnect");
    expect(log).not.toContain("api/webhooks");
  });

  it("takes the URL from any of Discord's hosts", async () => {
    expect((await connect(discordHook.url.replace("discord.com/api", "canary.discordapp.com/api/v10"))).status).toBe(200);
  });

  it("refuses anything else without calling it", async () => {
    // A fetch the fake does not know throws, which would answer 502.
    for (const url of [
      "https://example.com/api/webhooks/123456789012345678/" + "t".repeat(68),
      "https://discord.com.example.com/api/webhooks/123456789012345678/" + "t".repeat(68),
      "https://discord.com@example.com/api/webhooks/123456789012345678/" + "t".repeat(68),
      discordHook.url.replace("https", "http"),
      `${discordHook.url}/../../../users/@me`,
      `${discordHook.url}/github`,
      "",
      7,
    ]) {
      expect((await admin("PUT", "/webhook", { url })).status, String(url)).toBe(400);
    }
    expect(await state()).toMatchObject({ webhook: null });
  });

  it("keeps the old one when Discord does not know the new one or does not answer", async () => {
    await connect();
    for (const [outage, status] of [[404, 400], [401, 400], [500, 502], ["throw", 502]] as const) {
      discordHook.outage = outage;
      expect((await connect()).status).toBe(status);
    }
    expect(await state()).toMatchObject({ webhook: { name: "Arakun alerts" } });
  });

  it("needs the admin secret", async () => {
    const me = await signIn(5001, "someone");
    expect((await send("GET", "/admin/alerts", as(me.session))).status).toBe(401);
    expect((await send("PUT", "/admin/alerts/webhook", as(me.session), { url: discordHook.url })).status).toBe(401);
  });
});

describe("a test", () => {
  it("is posted, and a failure is kept until a post goes through", async () => {
    expect((await admin("POST", "/test")).status).toBe(409);
    await connect();
    discordHook.outage = 404;
    expect(await (await admin("POST", "/test")).json()).toMatchObject({
      failed: { at: expect.any(Number), why: "Discord says the webhook no longer exists. Connect a new one." },
    });
    discordHook.outage = "throw";
    expect(await (await admin("POST", "/test")).json()).toMatchObject({ failed: { why: "Discord could not be reached." } });
    discordHook.outage = null;
    expect(await (await admin("POST", "/test")).json()).toMatchObject({ failed: null });
    expect(discordHook.posts[0]).toMatchObject({ flags: 1 << 15, allowed_mentions: { parse: [] } });
    expect(shown(discordHook.posts[0]!).link).toBe("https://admin.example/alerts");
  });
});

describe("the kinds", () => {
  it("change one at a time, and refuse what is not one", async () => {
    expect(await (await admin("PUT", "/kinds", { beta: false })).json()).toMatchObject({ kinds: { ...ON, beta: false } });
    expect(await (await admin("PUT", "/kinds", { cloud: false })).json()).toMatchObject({ kinds: { ...ON, beta: false, cloud: false } });
    expect(await (await admin("PUT", "/kinds", { beta: true })).json()).toMatchObject({ kinds: { ...ON, cloud: false } });
    for (const bad of [{}, { other: true }, { beta: "yes" }, []]) expect((await admin("PUT", "/kinds", bad)).status).toBe(400);
  });
});

describe("requests and sign-ups", () => {
  const LEGACY = { CLOUD_REQUESTS_WEBHOOK: webhook.url, BETA_REQUESTS_WEBHOOK: webhook.url };

  async function person(id: number, login: string): Promise<string> {
    github.profiles.set(id, { id, login, created_at: "2020-01-01T00:00:00Z", public_repos: 1234, followers: 5, following: 1, email: "someone@example.com" });
    return (await signIn(id, login)).session;
  }
  const ask = (session: string) => send("POST", "/cloud/access", as(session), { terms: CLOUD_TERMS, reason: "a private reason" }, LEGACY);
  const signUp = (session: string) => send("POST", "/beta/ios", as(session), { email: "someone@example.com" }, LEGACY);

  it("go to the connected webhook alone, with public facts only", async () => {
    await connect();
    const session = await person(5101, "octocat");
    expect((await ask(session)).status).toBe(201);
    expect((await signUp(session)).status).toBe(201);
    expect(titles()).toEqual(["Cloud access request from octocat", "iOS beta sign-up from octocat"]);
    const [access, beta] = discordHook.posts.map(shown);
    expect(access!.link).toBe("https://admin.example/cloud");
    expect(beta!.link).toBe("https://admin.example/beta");
    expect(access!.folded).toContain("**Public repos:** 1,234");
    expect(JSON.stringify(discordHook.posts)).not.toMatch(/example\.com|private reason/);
    expect(webhook.bodies).toHaveLength(0);
  });

  it("show a login as it is, not as Markdown", async () => {
    await connect();
    await ask(await person(5106, "_mona_acme"));
    expect(titles()).toEqual(["Cloud access request from \\_mona\\_acme"]);
  });

  it("go nowhere when their kind is off", async () => {
    await connect();
    await admin("PUT", "/kinds", { access: false, beta: false });
    const session = await person(5102, "quiet");
    await ask(session);
    await signUp(session);
    expect(discordHook.posts).toHaveLength(0);
    expect(webhook.bodies).toHaveLength(0);
  });

  it("go to the older webhooks while none is connected", async () => {
    const session = await person(5103, "older");
    await ask(session);
    await signUp(session);
    expect(discordHook.posts).toHaveLength(0);
    expect(webhook.bodies).toHaveLength(2);
  });

  it("name no address, at either webhook, when the login is one", async () => {
    const session = await person(5104, "mailed");
    await env.DB.prepare("UPDATE accounts SET login = 'someone@example.com'").run();
    github.outage = 503;
    await signUp(session);
    await connect();
    await ask(session);
    expect(webhook.bodies).toHaveLength(1);
    expect(webhook.bodies[0]).not.toContain("example.com");
    expect(titles()).toEqual(["Cloud access request from an account without a GitHub login"]);
  });

  it("do not fail when Discord does", async () => {
    await connect();
    discordHook.outage = "throw";
    expect((await ask(await person(5105, "broken"))).status).toBe(201);
    expect(await state()).toMatchObject({ failed: { why: "Discord could not be reached." } });
  });
});

describe("widget reports", () => {
  it("are posted once for a version until they are decided", async () => {
    await connect();
    await env.DB.batch([
      env.DB.prepare("INSERT INTO widgets (id, name, about, license, repository, updated_at) VALUES ('ada/weather', 'Weather', '', 'MIT', '', 1)"),
      ...["1.2.0", "1.3.0"].map((v) =>
        env.DB.prepare("INSERT INTO widget_versions (widget_id, version, commit_sha, published_at, hash, files) VALUES ('ada/weather', ?, '', 1, '', '{}')").bind(v),
      ),
    ]);
    const report = async (version: string) => {
      const res = await send("POST", "/widgets/report", { "CF-Connecting-IP": freshIp() }, { id: "ada/weather", version, reason: "broken" });
      expect(res.status).toBe(202);
    };
    await report("1.2.0");
    await report("1.2.0");
    await report("1.3.0");
    expect(titles()).toEqual(["Widget reported: ada/weather 1.2.0", "Widget reported: ada/weather 1.3.0"]);
    expect(shown(discordHook.posts[1]!)).toMatchObject({ text: expect.stringContaining("\nOpen reports: 3"), link: "https://admin.example/widgets" });
    await env.DB.prepare("UPDATE widget_reports SET closed_at = 1").run();
    await report("1.2.0");
    expect(discordHook.posts).toHaveLength(3);
  });
});

describe("artifact reports", () => {
  it("are posted once for an artifact until they are decided, with nothing a person wrote", async () => {
    await connect();
    const [one, two] = ["a".repeat(24), "b".repeat(24)] as const;
    await env.DB.batch([
      env.DB.prepare("INSERT INTO accounts (id, login, created_at, last_seen_at) VALUES (1, 'maker', 1, 0)"),
      ...[one, two].map((id) => env.DB.prepare("INSERT INTO artifact_shares (id, account_id, title, size, created_at) VALUES (?, 1, 'Secret plans', 1, 1)").bind(id)),
    ]);
    const report = async (id: string) => {
      const res = await send("POST", "/artifacts/report", { "CF-Connecting-IP": freshIp() }, { id, reason: "harmful", note: "my own words" });
      expect(res.status).toBe(202);
    };
    await report(one);
    await report(one);
    await report(two);
    expect(titles()).toEqual(["Shared artifact reported", "Shared artifact reported"]);
    expect(shown(discordHook.posts[1]!)).toEqual({
      text: "### Shared artifact reported\nReason: harmful or illegal\nOpen reports: 3",
      folded: "",
      link: "https://admin.example/artifact-reports",
    });
    expect(JSON.stringify(discordHook.posts)).not.toMatch(/Secret plans|my own words|maker/);
    await env.DB.prepare("UPDATE artifact_reports SET closed_at = 1").run();
    await report(one);
    expect(discordHook.posts).toHaveLength(3);
    await admin("PUT", "/kinds", { artifacts: false });
    await env.DB.prepare("UPDATE artifact_reports SET closed_at = 1").run();
    await report(one);
    expect(discordHook.posts).toHaveLength(3);
  });
});

describe("cloud limits", () => {
  const phones = { ...panel, PUSHOVER_TOKEN: "app_test", PUSHOVER_USER: "group_test" } as typeof env;
  const facts = (awake: number): CloudFacts => ({ month: "2026-12", monthMs: 0, accounts: 0, machines: 0, awake });

  it("reach Discord without Pushover", async () => {
    await connect();
    await watchCloud(panel, facts(6));
    await watchCloud(panel, facts(6));
    await watchCloud(panel, facts(1));
    expect(titles()).toEqual(["Too many cloud machines awake", "Cloud machines back under the limit"]);
    expect(pushover.sent).toHaveLength(0);
  });

  it("are tried again at the place that failed, not at the other", async () => {
    await connect();
    discordHook.outage = 500;
    await watchCloud(phones, facts(6));
    discordHook.outage = null;
    await watchCloud(phones, facts(6));
    await watchCloud(phones, facts(6));
    expect(pushover.sent).toHaveLength(1);
    // One refused, one taken.
    expect(discordHook.posts).toHaveLength(2);
  });

  it("go to phones only with their kind off", async () => {
    await connect();
    await admin("PUT", "/kinds", { cloud: false });
    await watchCloud(phones, facts(6));
    expect(pushover.sent).toHaveLength(1);
    expect(discordHook.posts).toHaveLength(0);
  });

  it("are told again to a new webhook while they last", async () => {
    await connect();
    await watchCloud(panel, facts(6));
    await connect();
    await watchCloud(panel, facts(6));
    expect(discordHook.posts).toHaveLength(2);
  });
});

describe("the daily reminder", () => {
  async function daily(): Promise<void> {
    const ctx = createExecutionContext();
    await worker.scheduled(createScheduledController({ cron: DAILY, scheduledTime: NOW }), panel, ctx);
    await waitOnExecutionContext(ctx);
  }
  async function waiting(id: number, age: number, status = "pending"): Promise<void> {
    const at = NOW / 1000 - age;
    await env.DB.batch([
      env.DB.prepare("INSERT INTO accounts (id, login, created_at, last_seen_at) VALUES (?, ?, 1, 0)").bind(id, `user${id}`),
      env.DB.prepare("INSERT INTO cloud_access_requests (account_id, status, requested_at, decided_at, gh_login) VALUES (?, ?, ?, ?, 'x')").bind(id, status, at, status === "pending" ? null : at),
    ]);
  }

  it("counts what has waited more than a day, by queue", async () => {
    await connect();
    await waiting(1, 2 * DAY);
    await waiting(2, 3 * DAY);
    await waiting(3, DAY - 60);
    await waiting(4, 5 * DAY, "granted");
    await env.DB.prepare("INSERT INTO widget_reports (widget_id, version, reason, created_at) VALUES ('a/b', '1.0.0', 'broken', 1)").run();
    await daily();
    expect(discordHook.posts).toHaveLength(1);
    expect(shown(discordHook.posts[0]!)).toEqual({
      text: "### 3 things have waited more than 24 hours\nCloud access: 2\nWidget reports: 1",
      folded: "",
      link: "https://admin.example/",
    });
  });

  it("is not posted when nothing has, or when it is off", async () => {
    await connect();
    await waiting(1, 60);
    await daily();
    await admin("PUT", "/kinds", { reminder: false });
    await waiting(2, 2 * DAY);
    await daily();
    expect(discordHook.posts).toHaveLength(0);
  });
});
