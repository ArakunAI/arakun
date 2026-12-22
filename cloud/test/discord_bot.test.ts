// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { createExecutionContext, env, waitOnExecutionContext } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import worker from "../src/index";
import { ADMIN, call, discordBot, discordHook, shown } from "./helpers";

const withBot = { ...env, ...discordBot.env, ADMIN_URL: "https://admin.example" } as typeof env;
const LINK = `https://discord.com/channels/423456789012345678/${discordBot.channel}`;
const ADA = { id: "523456789012345678", username: "ada" };

/// Calls the Worker as an operator of the panel.
async function as(email: string | null, method: string, path: string, body?: unknown, using = withBot): Promise<Response> {
  const ctx = createExecutionContext();
  const headers = { "Content-Type": "application/json", ...ADMIN, ...(email && { "X-Arakun-Operator-Email": email }) };
  const res = await worker.fetch(new Request(`https://teams.test/admin/alerts${path}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) }), using, ctx);
  await waitOnExecutionContext(ctx);
  return res;
}

const connect = (channel: unknown = LINK) => as("ada@example.com", "PUT", "/channel", { channel });

/// Starts a link as `email` and gives the state Discord would hand back.
async function start(email: string): Promise<string> {
  const { url } = await (await as(email, "POST", "/link")).json<{ url: string }>();
  const params = new URL(url).searchParams;
  expect(params.get("redirect_uri")).toBe("https://admin.example/alerts");
  expect(params.get("scope")).toBe("identify");
  return params.get("state")!;
}

async function link(email: string, user: { id: string; username: string }): Promise<Response> {
  const state = await start(email);
  discordBot.codes.set("code", user);
  return as(email, "PUT", "/link", { code: "code", state });
}

describe("the bot's channel", () => {
  it("takes the place of a webhook, and gets the posts", async () => {
    await as(null, "PUT", "/webhook", { url: discordHook.url });
    const res = await connect();
    expect(res.status).toBe(200);
    expect(await res.json()).toMatchObject({ channel: { name: "operators" }, webhook: null, bot: { invite: expect.stringContaining("scope=bot&permissions=3072") } });
    expect(await (await as(null, "POST", "/test")).json()).toMatchObject({ failed: null });
    expect(discordHook.posts).toHaveLength(0);
    expect(shown(discordBot.posts[0]!)).toMatchObject({ text: "### Test from the admin panel\nAlerts reach this channel.", link: "https://admin.example/alerts" });
    await as(null, "DELETE", "/webhook");
    expect(await (await as(null, "GET", "")).json()).toMatchObject({ channel: null, webhook: null });
  });

  it("says why it can't be used, and keeps the old one", async () => {
    await connect();
    for (const bad of ["https://example.com/channels/1/2", "#operators", 7, `${LINK}/../../users/@me`]) {
      expect((await connect(bad)).status, String(bad)).toBe(400);
    }
    discordBot.refuses = 403;
    const refused = await connect();
    expect(refused.status).toBe(400);
    expect(await refused.text()).toContain("Add it to the server");
    expect(await (await as(null, "POST", "/test")).json()).toMatchObject({ channel: { name: "operators" }, failed: { why: expect.stringContaining("can't post") } });
  });

  it("needs the bot's keys", async () => {
    expect((await as("ada@example.com", "PUT", "/channel", { channel: LINK }, env)).status).toBe(409);
    expect((await as("ada@example.com", "POST", "/link", undefined, env)).status).toBe(409);
  });
});

describe("linking a Discord account", () => {
  it("names the operator, keeps no token, and is logged", async () => {
    const res = await link("ada@example.com", ADA);
    expect(res.status).toBe(200);
    expect(await res.json()).toMatchObject({ operators: [{ discord_id: ADA.id, name: "ada", email: "ada@example.com" }] });
    expect(discordBot.revoked).toHaveLength(1);
    const log = await (await call("GET", "/admin/log", ADMIN)).json<{ entries: { action: string; operator_login: string }[] }>();
    expect(log.entries[0]).toMatchObject({ action: "alerts.operator.link", operator_login: "ada@example.com" });
  });

  it("refuses a state that is another operator's, used or made up", async () => {
    // Else someone could send an operator a finished link and have their own
    // Discord account taken for the operator's.
    const state = await start("mallory@example.com");
    discordBot.codes.set("code", ADA);
    expect((await as("ada@example.com", "PUT", "/link", { code: "code", state })).status).toBe(400);
    expect((await as("ada@example.com", "PUT", "/link", { code: "code", state: "made-up" })).status).toBe(400);
    expect((await as("mallory@example.com", "PUT", "/link", { code: "code", state })).status).toBe(200);
    discordBot.codes.set("code", ADA);
    expect((await as("mallory@example.com", "PUT", "/link", { code: "code", state })).status).toBe(400);
  });

  it("needs an operator with a name, not the secret alone", async () => {
    expect((await as(null, "POST", "/link")).status).toBe(400);
  });

  it("keeps one account for an operator and one operator for an account", async () => {
    await link("ada@example.com", ADA);
    await link("ada@example.com", { id: "623456789012345678", username: "ada2" });
    const res = await link("grace@example.com", { id: "623456789012345678", username: "ada2" });
    expect((await res.json<{ operators: unknown[] }>()).operators).toEqual([expect.objectContaining({ email: "grace@example.com" })]);
  });

  it("can be removed by any operator", async () => {
    await link("ada@example.com", ADA);
    expect(await (await as("grace@example.com", "DELETE", `/operators/${ADA.id}`)).json()).toMatchObject({ operators: [] });
    expect((await as("grace@example.com", "DELETE", `/operators/${ADA.id}`)).status).toBe(404);
  });
});
