// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { createExecutionContext, env, waitOnExecutionContext } from "cloudflare:test";
import { beforeAll, beforeEach, describe, expect, it } from "vitest";
import { CLOUD_TERMS } from "../src/access_requests";
import worker from "../src/index";
import { ADMIN, appStore, as, call, discordBot, freshIp, github, shown, signIn, type CardComponent } from "./helpers";

const ADA = "523456789012345678";
const hex = (bytes: ArrayBuffer) => Array.from(new Uint8Array(bytes), (b) => b.toString(16).padStart(2, "0")).join("");
let keys: CryptoKeyPair;
let using: typeof env;

interface Answer {
  type: number;
  data: { flags: number; content: string; custom_id: string; components: [CardComponent] };
}

async function send(method: string, path: string, headers: Record<string, string>, body?: BodyInit, extra: Partial<Cloudflare.Env> = {}): Promise<Response> {
  const ctx = createExecutionContext();
  const res = await worker.fetch(new Request(`https://teams.test${path}`, { method, headers, body }), { ...using, ...extra }, ctx);
  await waitOnExecutionContext(ctx);
  return res;
}

/// Sends what Discord would, signed as Discord does.
async function interact(sent: object, at = Math.floor(Date.now() / 1000), extra: Partial<Cloudflare.Env> = {}): Promise<Response> {
  const body = JSON.stringify(sent);
  const signature = await crypto.subtle.sign("Ed25519", keys.privateKey, new TextEncoder().encode(at + body));
  return send("POST", "/discord/interactions", { "X-Signature-Ed25519": hex(signature), "X-Signature-Timestamp": String(at) }, body, extra);
}

const newest = () => discordBot.posts.at(-1)!;
const buttons = (post = newest()) => post.components[0].components!.find((c) => c.type === 1)!.components! as (CardComponent & { custom_id?: string })[];
const idOf = (label: string) => buttons().find((b) => b.label === label)!.custom_id!;

interface Who {
  user?: string;
  channel?: string;
}
const from = ({ user = ADA, channel = discordBot.channel }: Who) => ({ channel_id: channel, member: { user: { id: user } }, message: { components: newest().components } });

/// Presses a button on the newest card.
async function press(id: string, who: Who = {}): Promise<Answer> {
  return (await interact({ type: 3, data: { custom_id: id }, ...from(who) })).json();
}

/// Sends the dialog a button opened, with the reason typed in it.
async function submit(id: string, reason?: string, who: Who = {}): Promise<Answer> {
  const components = reason === undefined ? [{ type: 10 }] : [{ type: 10 }, { type: 18, component: { type: 4, custom_id: "reason", value: reason } }];
  return (await interact({ type: 5, data: { custom_id: id, components }, ...from(who) })).json();
}

/// Someone who asks for cloud access and signs up for the iOS beta.
async function person(githubId: number, login: string): Promise<{ id: number; session: string }> {
  github.profiles.set(githubId, { id: githubId, login, created_at: "2020-01-01T00:00:00Z", public_repos: 1, followers: 1, following: 1 });
  const { account_id: id, session } = await signIn(githubId, login);
  return { id, session };
}
const json = { "Content-Type": "application/json" };
const ask = (session: string) => send("POST", "/cloud/access", { ...as(session), ...json }, JSON.stringify({ terms: CLOUD_TERMS }));
const signUp = (session: string) => send("POST", "/beta/ios", { ...as(session), ...json }, JSON.stringify({ email: "someone@example.com" }));
const flags = async (id: number) => (await env.DB.prepare("SELECT flag FROM user_flags WHERE account_id = ?").bind(id).all<{ flag: string }>()).results.map((r) => r.flag);
const status = (table: string, id: number) => env.DB.prepare(`SELECT status, decided_by FROM ${table} WHERE account_id = ?`).bind(id).first();
const logged = async () => (await (await call("GET", "/admin/log", ADMIN)).json<{ entries: { action: string; operator_login: string | null; detail: unknown }[] }>()).entries;

beforeAll(async () => {
  keys = (await crypto.subtle.generateKey("Ed25519", true, ["sign", "verify"])) as CryptoKeyPair;
  const publicKey = hex((await crypto.subtle.exportKey("raw", keys.publicKey)) as ArrayBuffer);
  using = { ...env, ...discordBot.env, DISCORD_PUBLIC_KEY: publicKey, ADMIN_URL: "https://admin.example" } as typeof env;
});

beforeEach(async () => {
  await env.DB.batch(["widget_versions", "widgets", "widget_reports"].map((t) => env.DB.prepare(`DELETE FROM ${t}`)));
  await env.DB.prepare("INSERT INTO discord_operators (discord_id, name, email, linked_at) VALUES (?, 'ada_l', 'ada@example.com', 1)").bind(ADA).run();
  const res = await send("PUT", "/admin/alerts/channel", { ...ADMIN, ...json }, JSON.stringify({ channel: discordBot.channel }));
  expect(res.status).toBe(200);
});

describe("a request from Discord", () => {
  it("is answered only with a valid, recent signature", async () => {
    const at = Math.floor(Date.now() / 1000);
    expect(await (await interact({ type: 1 })).json()).toEqual({ type: 1 });
    expect((await interact({ type: 1 }, at - 600)).status).toBe(401);
    expect((await send("POST", "/discord/interactions", {}, "{}")).status).toBe(401);
    const forged = { "X-Signature-Ed25519": "0".repeat(128), "X-Signature-Timestamp": String(at) };
    expect((await send("POST", "/discord/interactions", forged, '{"type":1}')).status).toBe(401);
  });

  it("is refused, and the cards only link, without the public key", async () => {
    expect((await interact({ type: 1 }, undefined, { DISCORD_PUBLIC_KEY: undefined })).status).toBe(404);
    const { session } = await person(7001, "nokey");
    await send("POST", "/cloud/access", { ...as(session), ...json }, JSON.stringify({ terms: CLOUD_TERMS }), { DISCORD_PUBLIC_KEY: undefined });
    expect(buttons().map((b) => b.label)).toEqual(["Open in the panel"]);
  });
});

describe("an access request", () => {
  it("is approved with one press, under the operator's email", async () => {
    const { id, session } = await person(7101, "octocat");
    await ask(session);
    expect(buttons().map((b) => b.label ?? b.type)).toEqual(["Approve", "Decline", 25]);
    const answer = await press(idOf("Approve"));
    expect(answer.type).toBe(7);
    expect(shown(answer.data)).toEqual({
      text: "### Cloud access request from octocat\n**Approved by ada\\_l**",
      folded: expect.stringContaining("**Account:**"),
      link: "https://admin.example/cloud",
    });
    expect(buttons(answer.data as never)).toHaveLength(1);
    expect(await flags(id)).toEqual(["cloud"]);
    expect(await status("cloud_access_requests", id)).toEqual({ status: "granted", decided_by: "ada@example.com" });
    expect((await logged())[0]).toMatchObject({ action: "cloud.grant", operator_login: "ada@example.com", detail: { via: "discord" } });
    expect(JSON.stringify(answer)).not.toContain("ada@");
  });

  it("is declined only after the dialog", async () => {
    const { id, session } = await person(7102, "octocat");
    await ask(session);
    const dialog = await press(idOf("Decline"));
    expect(dialog).toMatchObject({ type: 9, data: { title: "Decline this request?", components: [{ content: "They can ask again in 30 days." }] } });
    expect(await status("cloud_access_requests", id)).toMatchObject({ status: "pending" });
    expect(shown((await submit(dialog.data.custom_id)).data).text).toContain("**Declined by ada\\_l**");
    expect(await status("cloud_access_requests", id)).toMatchObject({ status: "declined" });
    expect(await flags(id)).toEqual([]);
  });

  it("stays as it was decided in the panel", async () => {
    const { id, session } = await person(7103, "octocat");
    await ask(session);
    await call("PUT", `/admin/cloud/requests/${id}/decline`, ADMIN);
    expect(shown((await press(idOf("Approve"))).data).text).toContain("Already decided. Nothing was changed.");
    expect(await flags(id)).toEqual([]);
    // Granted, then the access taken away: an old card must not give it back.
    await call("PUT", `/admin/cloud/requests/${id}/grant`, ADMIN);
    await call("DELETE", `/admin/users/${id}/flags/cloud`, ADMIN);
    const before = (await logged()).length;
    await press(idOf("Approve"));
    await submit(idOf("Decline"));
    expect(await flags(id)).toEqual([]);
    expect(await logged()).toHaveLength(before);
  });
});

describe("who presses", () => {
  it("must be a linked operator, in the connected channel", async () => {
    const { id, session } = await person(7201, "octocat");
    await ask(session);
    const approve = idOf("Approve");
    const stranger = await press(approve, { user: "623456789012345678" });
    expect(stranger).toMatchObject({ type: 4, data: { flags: 64, content: expect.stringContaining("not linked to an operator") } });
    expect(await submit(idOf("Decline"), undefined, { user: "623456789012345678" })).toMatchObject({ type: 4 });
    expect(await press(approve, { channel: "723456789012345678" })).toMatchObject({ type: 4, data: { flags: 64 } });
    await send("DELETE", `/admin/alerts/operators/${ADA}`, ADMIN);
    expect(await press(approve)).toMatchObject({ type: 4, data: { content: expect.stringContaining("not linked") } });
    expect(await status("cloud_access_requests", id)).toMatchObject({ status: "pending" });
  });

  it("gets a sentence for a button that is not known", async () => {
    await ask((await person(7202, "octocat")).session);
    for (const id of ["", "access.grant:cloud:x", "access.grant:nothing:1", "reports.close:a:b", "other:1:2"]) {
      expect(await press(id), id).toMatchObject({ type: 4, data: { content: expect.stringContaining("no longer works") } });
    }
  });
});

describe("a beta sign-up", () => {
  it("is admitted after a dialog that only the presser sees, with the email", async () => {
    const { id, session } = await person(7303, "octocat");
    await signUp(session);
    expect(buttons().map((b) => b.label ?? b.type)).toEqual(["Admit", "Decline", 25]);
    expect(JSON.stringify(newest())).not.toContain("someone@");
    const dialog = await press(idOf("Admit"));
    expect(dialog).toMatchObject({ type: 9, data: { custom_id: idOf("Admit") } });
    expect(JSON.stringify(dialog.data.components)).toContain("someone@example.com");
    expect(JSON.stringify(dialog.data.components)).toContain("TestFlight");
    expect(await status("beta_signups", id)).toMatchObject({ status: "pending" });
    const answer = await submit(dialog.data.custom_id);
    expect(shown(answer.data)).toMatchObject({ text: expect.stringContaining("**Admitted by ada\\_l**"), link: "https://admin.example/beta" });
    expect(JSON.stringify(answer)).not.toContain("someone@");
    expect(await status("beta_signups", id)).toEqual({ status: "admitted", decided_by: "ada@example.com" });
    expect((await logged())[0]).toMatchObject({ action: "beta.admit", operator_login: "ada@example.com", detail: { via: "discord" } });
  });

  it("joins the TestFlight group after the press is answered, and a failure tells only the presser", async () => {
    const { id, session } = await person(7305, "octocat");
    await signUp(session);
    const admit = idOf("Admit");
    const says = async (type: number, data: object) =>
      (await interact({ type, application_id: "223456789012345678", token: "press-token", data: { custom_id: admit, ...data }, ...from({}) }, undefined, appStore.env())).json<Answer>();
    expect(JSON.stringify((await says(3, {})).data.components)).toContain("to the TestFlight group");

    appStore.refuses = { status: 422, detail: "The group is full." };
    expect(await says(5, { components: [] })).toEqual({ type: 6 });
    expect(discordBot.later).toEqual([
      { line: "POST /webhooks/223456789012345678/press-token", body: expect.objectContaining({ flags: 64, content: "App Store Connect: The group is full. The sign-up was not decided." }) },
    ]);
    expect(await status("beta_signups", id)).toMatchObject({ status: "pending" });

    appStore.refuses = null;
    expect(await says(5, { components: [] })).toEqual({ type: 6 });
    expect(discordBot.later[1]!.line).toBe("PATCH /webhooks/223456789012345678/press-token/messages/@original");
    expect(shown(discordBot.later[1]!.body as never).text).toContain("**Admitted by ada\\_l**");
    expect(await status("beta_signups", id)).toMatchObject({ status: "admitted" });
    expect(appStore.group.size).toBe(1);
  });

  it("that was declined since opens no dialog and stays declined", async () => {
    const { id, session } = await person(7304, "octocat");
    await signUp(session);
    await call("PUT", `/admin/beta/signups/${id}/ios/decline`, ADMIN);
    expect(shown((await press(idOf("Admit"))).data).text).toContain("Already decided");
    expect(shown((await submit(idOf("Admit"))).data).text).toContain("Already decided");
    expect(await status("beta_signups", id)).toMatchObject({ status: "declined" });
  });

  it("can be declined", async () => {
    const { id, session } = await person(7301, "octocat");
    await signUp(session);
    expect((await press(idOf("Decline"))).type).toBe(9);
    expect(shown((await submit(idOf("Decline"))).data)).toMatchObject({ text: expect.stringContaining("Declined by"), link: "https://admin.example/beta" });
    expect(await status("beta_signups", id)).toMatchObject({ status: "declined" });
  });

  it("that was admitted since stays admitted", async () => {
    const { id, session } = await person(7302, "octocat");
    await signUp(session);
    await call("PUT", `/admin/beta/signups/${id}/ios/admit`, ADMIN);
    expect(shown((await submit(idOf("Decline"))).data).text).toContain("Already decided");
    expect(await status("beta_signups", id)).toMatchObject({ status: "admitted" });
  });
});

describe("a widget report", () => {
  const report = () => send("POST", "/widgets/report", { "CF-Connecting-IP": freshIp(), ...json }, JSON.stringify({ id: "ada/weather", version: "1.2.0", reason: "broken" }));
  const open = () => env.DB.prepare("SELECT COUNT(*) AS n FROM widget_reports WHERE closed_at IS NULL").first<number>("n");
  const pulled = () => env.DB.prepare("SELECT pulled_reason FROM widget_versions").first<string | null>("pulled_reason");
  beforeEach(async () => {
    await env.DB.batch([
      env.DB.prepare("INSERT INTO widgets (id, name, about, license, repository, updated_at) VALUES ('ada/weather', 'Weather', '', 'MIT', '', 1)"),
      env.DB.prepare("INSERT INTO widget_versions (widget_id, version, commit_sha, published_at, hash, files) VALUES ('ada/weather', '1.2.0', '', 1, '', '{}')"),
    ]);
    await report();
    await report();
  });

  it("closes with the others of its version", async () => {
    expect(shown((await press(idOf("Close reports"))).data).text).toContain("**2 reports closed by ada\\_l**");
    expect(await open()).toBe(0);
    expect(await pulled()).toBeNull();
    expect(shown((await press(idOf("Close reports"))).data).text).toContain("Already decided");
  });

  it("pulls the version with a reason, and closes", async () => {
    const id = idOf("Pull version");
    expect((await press(id)).type).toBe(9);
    expect(await submit(id, "  ")).toMatchObject({ type: 4 });
    expect(await pulled()).toBeNull();
    expect(shown((await submit(id, "It crashes")).data).text).toContain("**Version pulled by ada\\_l**");
    expect(await pulled()).toBe("It crashes");
    expect(await open()).toBe(0);
    expect(shown((await submit(id, "Another")).data).text).toContain("Already decided");
    expect(await pulled()).toBe("It crashes");
  });
});

describe("an artifact report", () => {
  const share = "a".repeat(24);
  const open = () => env.DB.prepare("SELECT COUNT(*) AS n FROM artifact_reports WHERE closed_at IS NULL").first<number>("n");
  const kept = () => env.DB.prepare("SELECT 1 FROM artifact_shares WHERE id = ?").bind(share).first();
  beforeEach(async () => {
    const { id } = await person(7401, "maker");
    await env.DB.prepare("INSERT INTO artifact_shares (id, account_id, title, size, created_at) VALUES (?, ?, 'Plans', 1, 1)").bind(share, id).run();
    await env.ARTIFACTS!.put(share, "<h1>Plans</h1>");
    for (const reason of ["harmful", "other"]) {
      const res = await send("POST", "/artifacts/report", { "CF-Connecting-IP": freshIp(), ...json }, JSON.stringify({ id: share, reason }));
      expect(res.status).toBe(202);
    }
  });

  it("closes with the others of its artifact, which stays", async () => {
    const answer = await press(idOf("Close reports"));
    expect(shown(answer.data)).toMatchObject({ text: expect.stringContaining("**2 reports closed by ada\\_l**"), link: "https://admin.example/artifact-reports" });
    expect(await open()).toBe(0);
    expect(await kept()).not.toBeNull();
    expect((await logged())[0]).toMatchObject({ action: "artifacts.report.close", operator_login: "ada@example.com", detail: { share_id: share, reports: 2, via: "discord" } });
    // The card is older than the decision: the artifact stays.
    expect(shown((await submit(idOf("Remove artifact"))).data).text).toContain("Already decided");
    expect(await kept()).not.toBeNull();
  });

  it("removes the artifact only after the dialog", async () => {
    const id = idOf("Remove artifact");
    expect(await press(id)).toMatchObject({ type: 9, data: { title: "Remove this artifact?" } });
    expect(await kept()).not.toBeNull();
    expect(shown((await submit(id)).data).text).toContain("**Artifact removed by ada\\_l**");
    expect(await kept()).toBeNull();
    expect(await env.ARTIFACTS!.head(share)).toBeNull();
    expect(await open()).toBe(0);
    expect((await logged())[0]).toMatchObject({ action: "artifacts.share.remove", detail: { share_id: share, via: "discord" } });
    expect(shown((await submit(id)).data).text).toContain("Already decided");
  });
});
