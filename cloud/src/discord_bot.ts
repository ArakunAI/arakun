// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The Arakun bot in Discord: posting to the channel the alerts go to
// (discord_alerts.ts), and which Discord account is which operator.
//
// An operator links their own account through Discord's sign-in, which comes
// back to the panel's Alerts page. The state in between belongs to that
// operator: nobody can make another operator link an account that is not
// theirs. Only the ID and the name are asked for, and Discord's token is
// revoked right after.
//
// https://docs.discord.com/developers/topics/oauth2

import { primary } from "./d1_replicas";
import { log } from "./telemetry";
import { b64url, discard, isObject, now, type Env } from "./util";

const API = "https://discord.com/api/v10";
const TIMEOUT_MS = 10_000;
/// Discord asks every bot to name itself this way.
const USER_AGENT = "DiscordBot (https://arakun.ai, 1)";
/// View Channel and Send Messages.
const PERMISSIONS = String((1 << 10) | (1 << 11));
/// A channel's link, as Discord's Copy Link gives it, or its ID alone.
const CHANNEL = /^(?:https:\/\/(?:(?:canary|ptb)\.)?discord(?:app)?\.com\/channels\/\d{17,20}\/)?(\d{17,20})\/?$/;
/// A text or an announcement channel.
const CHANNEL_TYPES: unknown[] = [0, 5];
const STATE_PREFIX = "discord_alerts:link:";
const STATE = /^[A-Za-z0-9_-]{43}$/;
const STATE_SECONDS = 600;
const SNOWFLAKE = /^\d{17,20}$/;
const MAX_NAME = 100;

export interface Bot {
  appId: string;
  token: string;
  clientSecret: string;
}

export interface DiscordOperator {
  discord_id: string;
  name: string;
  email: string;
  linked_at: number;
}

/// The bot's keys, or null when it is not set up (README.md, "The Discord bot").
export function botOf(env: Env): Bot | null {
  const { DISCORD_APP_ID: appId, DISCORD_BOT_TOKEN: token, DISCORD_CLIENT_SECRET: clientSecret } = env;
  return appId && token && clientSecret ? { appId, token, clientSecret } : null;
}

/// Discord's page that adds the bot to a server.
export function inviteUrl(bot: Bot): string {
  return authorizeUrl({ client_id: bot.appId, scope: "bot", permissions: PERMISSIONS });
}

function authorizeUrl(params: Record<string, string>): string {
  return `https://discord.com/oauth2/authorize?${new URLSearchParams(params)}`;
}

/// Calls Discord, or answers null when it could not be reached.
async function ask(method: string, path: string, authorization: string | null, body?: URLSearchParams | object): Promise<Response | null> {
  const form = body instanceof URLSearchParams;
  try {
    return await fetch(API + path, {
      method,
      redirect: "manual",
      headers: {
        ...(authorization !== null && { Authorization: authorization }),
        "User-Agent": USER_AGENT,
        ...(body && { "Content-Type": form ? "application/x-www-form-urlencoded" : "application/json" }),
      },
      body: form ? body.toString() : body && JSON.stringify(body),
      signal: AbortSignal.timeout(TIMEOUT_MS),
    });
  } catch {
    log.warn("Discord could not be reached");
    return null;
  }
}

const UNREACHABLE = "Discord could not be reached.";

/// What Discord's refusal means for the operator who set the bot up.
function refusal(status: number): string {
  if (status === 401) return "Discord does not accept the bot's token.";
  if (status === 403 || status === 404) return "The bot can't post in this channel. Add it to the server and let it view the channel and send messages.";
  return `Discord answered with error ${status}.`;
}

/// Null when Discord took the message, or why it did not.
export async function postAsBot(env: Env, channel: string, message: object): Promise<string | null> {
  const bot = botOf(env);
  if (!bot) return "The bot's keys are not set.";
  const res = await ask("POST", `/channels/${channel}/messages`, `Bot ${bot.token}`, message);
  if (!res) return UNREACHABLE;
  await discard(res);
  if (res.ok) return null;
  log.warn("Discord refused an alert", { status: res.status });
  return refusal(res.status);
}

/// Finishes a press that was answered with "later": changes the card it was
/// on, or sends a message. The press's own token allows it, for 15 minutes.
export async function finishPress(app: string, token: string, how: "card" | "message", data: object): Promise<void> {
  const path = `/webhooks/${encodeURIComponent(app)}/${encodeURIComponent(token)}`;
  const res = await (how === "card" ? ask("PATCH", `${path}/messages/@original`, null, data) : ask("POST", path, null, data));
  if (!res) return;
  await discard(res);
  if (!res.ok) log.warn("Discord refused the outcome of a press", { status: res.status });
}

/// The channel an operator named, as the bot sees it, or why it can't be used.
export async function findChannel(bot: Bot, given: string): Promise<{ channel: string; name: string } | string> {
  const channel = CHANNEL.exec(given.trim())?.[1];
  if (!channel) return "That is not a link to a Discord channel. It starts with https://discord.com/channels/.";
  const res = await ask("GET", `/channels/${channel}`, `Bot ${bot.token}`);
  if (!res) return UNREACHABLE;
  if (!res.ok) {
    await discard(res);
    return refusal(res.status);
  }
  const found: unknown = await res.json().catch(() => null);
  if (!isObject(found) || !CHANNEL_TYPES.includes(found["type"]) || typeof found["name"] !== "string") return "The alerts need a text channel.";
  return { channel, name: found["name"].slice(0, MAX_NAME) };
}

/// Where Discord sends an operator back to. The same address is set in the
/// Discord app, under OAuth2.
function redirectUri(env: Env): string {
  return `${(env.ADMIN_URL ?? "").replace(/\/+$/, "")}/alerts`;
}

/// Discord's page that asks the operator which account is theirs.
export async function startLink(env: Env, bot: Bot, email: string): Promise<string> {
  const state = b64url(crypto.getRandomValues(new Uint8Array(32)));
  await env.CONFIG.put(STATE_PREFIX + state, email, { expirationTtl: STATE_SECONDS });
  return authorizeUrl({ client_id: bot.appId, response_type: "code", scope: "identify", prompt: "consent", state, redirect_uri: redirectUri(env) });
}

/// Links the account behind `code` to the operator, in place of the one they
/// had. Null when it is linked, or why it is not.
export async function finishLink(env: Env, bot: Bot, email: string, code: string, state: string): Promise<string | null> {
  const key = STATE_PREFIX + state;
  if (!STATE.test(state) || (await env.CONFIG.get(key)) !== email) return "This link has expired. Link your account again.";
  await env.CONFIG.delete(key);
  const basic = `Basic ${btoa(`${bot.appId}:${bot.clientSecret}`)}`;
  const answer = await ask("POST", "/oauth2/token", basic, new URLSearchParams({ grant_type: "authorization_code", code, redirect_uri: redirectUri(env) }));
  if (!answer) return UNREACHABLE;
  const token = await field(answer, "access_token");
  if (!token) return "Discord did not confirm the account. Link it again.";
  const me = await ask("GET", "/users/@me", `Bearer ${token}`);
  const user: unknown = me?.ok ? await me.json().catch(() => null) : null;
  const revoked = await ask("POST", "/oauth2/token/revoke", basic, new URLSearchParams({ token, token_type_hint: "access_token" }));
  if (revoked) await discard(revoked);
  if (!isObject(user) || typeof user["id"] !== "string" || !SNOWFLAKE.test(user["id"]) || typeof user["username"] !== "string") {
    return "Discord did not say which account it is. Link it again.";
  }
  await env.DB.batch([
    env.DB.prepare("DELETE FROM discord_operators WHERE discord_id = ?1 OR email = ?2").bind(user["id"], email),
    env.DB.prepare("INSERT INTO discord_operators (discord_id, name, email, linked_at) VALUES (?, ?, ?, ?)").bind(
      user["id"],
      user["username"].slice(0, MAX_NAME),
      email,
      now(),
    ),
  ]);
  return null;
}

async function field(res: Response, name: string): Promise<string | null> {
  const body: unknown = await res.json().catch(() => null);
  const value = res.ok && isObject(body) ? body[name] : null;
  return typeof value === "string" ? value : null;
}

export async function linkedOperators(env: Env): Promise<DiscordOperator[]> {
  return (await env.DB.prepare("SELECT discord_id, name, email, linked_at FROM discord_operators ORDER BY email").all<DiscordOperator>()).results;
}

/// The operator a Discord account belongs to, or null. From the primary: a
/// link removed a moment ago must not count.
export async function operatorOf(env: Env, discordId: string): Promise<DiscordOperator | null> {
  return primary(env.DB).prepare("SELECT discord_id, name, email, linked_at FROM discord_operators WHERE discord_id = ?").bind(discordId).first<DiscordOperator>();
}

/// Removes a link, and answers whose it was, or null when there is none.
export async function unlink(env: Env, discordId: string): Promise<string | null> {
  const row = await env.DB.prepare("DELETE FROM discord_operators WHERE discord_id = ? RETURNING email").bind(discordId).first<{ email: string }>();
  return row?.email ?? null;
}
