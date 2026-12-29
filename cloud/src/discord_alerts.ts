// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Alerts in Discord about what needs an operator: a new access request, beta
// sign-up, widget report or artifact report, a cloud limit passed (alerts.ts), and once a day
// what has waited more than a day. An operator connects one place in the admin
// panel, a channel the Arakun bot posts in (discord_bot.ts) or a plain Discord
// webhook, and picks the kinds:
//
//   GET    /admin/alerts                 → the state: { channel: { name } | null, webhook: { name } | null,
//                                          failed: { at, why } | null, kinds, bot: { invite } | null, operators }
//   PUT    /admin/alerts/channel         → connects a channel to the bot, { channel: its link }; answers the state
//   PUT    /admin/alerts/webhook         → connects a webhook, { url }; answers the state
//   DELETE /admin/alerts/webhook         → disconnects either
//   POST   /admin/alerts/test            → posts a test message; answers the state
//   PUT    /admin/alerts/kinds           → turns kinds on or off, { <kind>: boolean }; answers the state
//   POST   /admin/alerts/link            → { url }: where the operator links their Discord account
//   PUT    /admin/alerts/link            → finishes that, { code, state }; answers the state
//   DELETE /admin/alerts/operators/<id>  → removes a linked Discord account; answers the state
//
// The webhook's URL is a secret: whoever has it can post to the channel. It is
// in KV, and no route answers with it and no log line has it.
//
// While a channel or a webhook is connected, requests and sign-ups go to it alone, not to
// CLOUD_REQUESTS_WEBHOOK or BETA_REQUESTS_WEBHOOK, also when their kind is off.
//
// A post pings no one and carries no email address and nothing a person wrote.
// It is a card of Discord's message components, and its button opens the
// panel: https://docs.discord.com/developers/components/reference

import { record, type Operator } from "./admin_log";
import { botOf, findChannel, finishLink, inviteUrl, linkedOperators, postAsBot, startLink, unlink } from "./discord_bot";
import { log, report } from "./telemetry";
import { DAY, discard, error, isObject, jsonBody, now, type Env } from "./util";

/// The one connected place, from before the bot: a webhook or a channel.
const PLACE_KEY = "discord_alerts:webhook";
const KINDS_KEY = "discord_alerts:kinds";
const FAILED_KEY = "discord_alerts:failed";
/// Before the KV keys that say which cloud alert this channel was sent
/// (alerts.ts).
export const SENT_PREFIX = "alert:discord:";

export const ALERT_KINDS = ["access", "beta", "widgets", "artifacts", "cloud", "reminder"] as const;
export type AlertKind = (typeof ALERT_KINDS)[number];
type Kinds = Record<AlertKind, boolean>;

/// The webhook URL Discord's Copy button gives, on any of its hosts. Rebuilt
/// from its ID and token before use, so a call only ever goes to discord.com.
const WEBHOOK_URL = /^https:\/\/(?:(?:canary|ptb)\.)?discord(?:app)?\.com\/api\/(?:v\d{1,2}\/)?webhooks\/(\d{17,20})\/([A-Za-z0-9_-]{20,200})\/?$/;
const TIMEOUT_MS = 10_000;
const MAX_BODY = 4096;
const OPERATOR_PATH = /^\/admin\/alerts\/operators\/(\d{17,20})$/;
/// The longest name Discord gives a webhook.
const MAX_NAME = 80;

const AMBER = 0xffb547;
const RED = 0xf85149;
const GRAY = 0xa3a3a3;

/// A webhook, or a channel the bot posts in, by its ID.
type Place = { name: string } & ({ url: string } | { channel: string });

// The component types a card is made of.
export const ACTION_ROW = 1;
const BUTTON = 2;
export const TEXT = 10;
const CONTAINER = 17;
const COLLAPSIBLE = 24;
const OVERFLOW_MENU = 25;
const MENU_ITEM = 26;
const BUTTON_STYLE = { main: 1, other: 2, link: 5 };
const MENU_LINK_STYLE = 3;
/// The message flag that lets a message be made of components alone.
export const IS_COMPONENTS_V2 = 1 << 15;
/// The longest custom ID Discord takes.
const MAX_CUSTOM_ID = 100;
const OPEN = "Open in the panel";

/// Why the last post failed, in a sentence for the operator.
interface Failed {
  at: number;
  why: string;
}

export interface Post {
  title: string;
  text?: string;
  /// The panel's page the button opens, such as `/cloud`.
  page: string;
  tone?: "attention" | "error" | "quiet";
  /// The facts about the account, folded away until someone opens them.
  account?: { name: string; value: string }[];
  /// The buttons that decide, when the bot posts it. The first one stands out
  /// when it is what the operator most likely wants (`main`).
  decide?: Decision[];
}

/// A button that decides: `id` is what Discord hands back when it is pressed
/// (discord_actions.ts).
export interface Decision {
  id: string;
  label: string;
  main?: boolean;
}

/// The connected place and what it is sent.
export interface Discord {
  kinds: Kinds;
  post(post: Post): Promise<boolean>;
}

/// The connected place, or null without one.
export async function discord(env: Env): Promise<Discord | null> {
  const place = await env.CONFIG.get<Place>(PLACE_KEY, "json");
  if (!place) return null;
  return { kinds: await readKinds(env), post: (post) => send(env, place, post) };
}

/// The ID of the channel the bot posts in, or null.
export async function connectedChannel(env: Env): Promise<string | null> {
  const place = await env.CONFIG.get<Place>(PLACE_KEY, "json");
  return place && "channel" in place ? place.channel : null;
}

/// Posts one alert when a place is connected and its kind is on, and says
/// whether a place is connected at all. When KV does not answer, none is, so
/// the caller falls back to its own webhook.
export async function alertDiscord(env: Env, kind: AlertKind, post: Post): Promise<boolean> {
  let to: Discord | null;
  try {
    to = await discord(env);
  } catch (e) {
    report("the Discord alerts could not be read", e, { kind });
    return false;
  }
  if (to?.kinds[kind]) await to.post(post);
  return to !== null;
}

/// A page of the admin panel, behind its sign-in. Undefined without ADMIN_URL.
export function panelUrl(env: Env, page: string): string | undefined {
  return env.ADMIN_URL ? env.ADMIN_URL.replace(/\/+$/, "") + page : undefined;
}

async function readKinds(env: Env): Promise<Kinds> {
  const saved = await env.CONFIG.get<Partial<Kinds>>(KINDS_KEY, "json");
  // On unless turned off, so a kind added later is on.
  return Object.fromEntries(ALERT_KINDS.map((k) => [k, saved?.[k] !== false])) as Kinds;
}

/// Text as it is, not as Markdown: a login or a widget's name can have `_`.
export function plain(text: string): string {
  return text.replace(/[\\`*_~|<>[\]#]/g, "\\$&");
}

/// The card's buttons. The link moves into a menu when a decision comes first.
function buttons(url: string | undefined, decide: Decision[]): object[] {
  const decisions = decide.map((d) => ({ type: BUTTON, style: d.main ? BUTTON_STYLE.main : BUTTON_STYLE.other, label: d.label, custom_id: d.id }));
  if (!url) return decisions;
  return decide.some((d) => d.main)
    ? [...decisions, { type: OVERFLOW_MENU, groups: [{ components: [{ type: MENU_ITEM, style: MENU_LINK_STYLE, label: OPEN, url }] }] }]
    : [linkButton(url), ...decisions];
}

export function linkButton(url: string): object {
  return { type: BUTTON, style: BUTTON_STYLE.link, label: OPEN, url };
}

function card(env: Env, { title, text, page, tone = "attention", account, decide = [] }: Post): object {
  const row = buttons(panelUrl(env, page), decide.some((d) => d.id.length > MAX_CUSTOM_ID) ? [] : decide);
  return {
    type: CONTAINER,
    accent_color: { attention: AMBER, error: RED, quiet: GRAY }[tone],
    components: [
      { type: TEXT, content: `### ${plain(title)}${text ? `\n${plain(text)}` : ""}` },
      ...(account
        ? [
            {
              type: COLLAPSIBLE,
              items: [
                {
                  label: "Account details",
                  components: [{ type: TEXT, content: account.map((f) => `**${f.name}:** ${plain(f.value)}`).join("\n") }],
                },
              ],
            },
          ]
        : []),
      ...(row.length > 0 ? [{ type: ACTION_ROW, components: row }] : []),
    ],
  };
}

async function send(env: Env, place: Place, post: Post): Promise<boolean> {
  // Only an app's own message can have buttons that decide, and only with the
  // key that proves a press came from Discord can one be answered.
  const decides = "channel" in place && env.DISCORD_PUBLIC_KEY;
  const message = { flags: IS_COMPONENTS_V2, components: [card(env, decides ? post : { ...post, decide: [] })], allowed_mentions: { parse: [] } };
  const why =
    "channel" in place
      ? await postAsBot(env, place.channel, message)
      : // Without with_components, Discord drops the components of a webhook
        // that no app owns.
        await deliver(`${place.url}?with_components=true`, message);
  try {
    if (why !== null) await env.CONFIG.put(FAILED_KEY, JSON.stringify({ at: now(), why } satisfies Failed));
    else if ((await env.CONFIG.get(FAILED_KEY)) !== null) await env.CONFIG.delete(FAILED_KEY);
  } catch (e) {
    // KV takes one write a second to a key. The post itself is decided.
    report("the state of the Discord alerts was not saved", e);
  }
  return why === null;
}

/// Null when Discord took the message, or why it did not.
async function deliver(webhook: string, body: object): Promise<string | null> {
  try {
    const res = await fetch(webhook, {
      method: "POST",
      redirect: "manual",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
      signal: AbortSignal.timeout(TIMEOUT_MS),
    });
    await discard(res);
    if (res.ok) return null;
    log.warn("Discord refused an alert", { status: res.status });
    return isGone(res.status) ? "Discord says the webhook no longer exists. Connect a new one." : `Discord answered with error ${res.status}.`;
  } catch {
    log.warn("Discord could not be reached");
    return "Discord could not be reached.";
  }
}

/// How Discord answers for a deleted webhook or a wrong token.
function isGone(status: number): boolean {
  return status === 401 || status === 404;
}

/// The daily run: one post with what has waited more than a day, or none.
export async function remind(env: Env, nowMs: number): Promise<void> {
  const to = await discord(env);
  if (!to?.kinds.reminder) return;
  const before = Math.floor(nowMs / 1000) - DAY;
  const queues = [
    { name: "Cloud access", from: "cloud_access_requests WHERE status = 'pending' AND requested_at" },
    { name: "Teams access", from: "teams_access_requests WHERE status = 'pending' AND requested_at" },
    { name: "Artifact sharing", from: "artifact_access_requests WHERE status = 'pending' AND requested_at" },
    { name: "Phone betas", from: "beta_signups WHERE status = 'pending' AND requested_at" },
    { name: "Widget reports", from: "widget_reports WHERE closed_at IS NULL AND created_at" },
    { name: "Artifact reports", from: "artifact_reports WHERE closed_at IS NULL AND created_at" },
  ];
  const counts = await env.DB.batch<{ n: number }>(queues.map((q) => env.DB.prepare(`SELECT COUNT(*) AS n FROM ${q.from} < ?`).bind(before)));
  const waiting = queues.map((q, i) => ({ name: q.name, n: counts[i]!.results[0]!.n })).filter((q) => q.n > 0);
  const total = waiting.reduce((sum, q) => sum + q.n, 0);
  if (total === 0) return;
  await to.post({
    title: `${total} ${total === 1 ? "thing has" : "things have"} waited more than 24 hours`,
    text: waiting.map((q) => `${q.name}: ${q.n}`).join("\n"),
    page: "/",
    tone: "quiet",
  });
}

/// The operator's side, called from admin.ts. Null when the path is not one.
export async function adminAlerts(request: Request, env: Env, url: URL, ctx: ExecutionContext, op: Operator): Promise<Response | null> {
  switch (`${request.method} ${url.pathname}`) {
    case "GET /admin/alerts":
      return state(env);
    case "PUT /admin/alerts/channel":
      return connectChannel(request, env, ctx, op);
    case "POST /admin/alerts/link":
      return link(env, op);
    case "PUT /admin/alerts/link":
      return linked(request, env, ctx, op);
    case "PUT /admin/alerts/webhook":
      return connect(request, env, ctx, op);
    case "DELETE /admin/alerts/webhook":
      return disconnect(env, ctx, op);
    case "POST /admin/alerts/test":
      return test(env);
    case "PUT /admin/alerts/kinds":
      return setKinds(request, env, ctx, op);
  }
  const operator = OPERATOR_PATH.exec(url.pathname);
  if (operator && request.method === "DELETE") return removeOperator(env, ctx, op, operator[1]!);
  return null;
}

async function state(env: Env): Promise<Response> {
  const [place, failed, kinds, operators] = await Promise.all([
    env.CONFIG.get<Place>(PLACE_KEY, "json"),
    env.CONFIG.get<Failed>(FAILED_KEY, "json"),
    readKinds(env),
    linkedOperators(env),
  ]);
  const bot = botOf(env);
  const name = place && { name: place.name };
  const isChannel = place !== null && "channel" in place;
  return Response.json({
    channel: isChannel ? name : null,
    webhook: isChannel ? null : name,
    failed: place && failed,
    kinds,
    bot: bot && { invite: inviteUrl(bot) },
    operators,
  });
}

async function connect(request: Request, env: Env, ctx: ExecutionContext, op: Operator): Promise<Response> {
  const body = await jsonBody(request, MAX_BODY);
  const given = isObject(body) ? body["url"] : undefined;
  const parts = typeof given === "string" ? WEBHOOK_URL.exec(given.trim()) : null;
  if (!parts) return error(400, "That is not a Discord webhook URL. It starts with https://discord.com/api/webhooks/.");
  const url = `https://discord.com/api/webhooks/${parts[1]}/${parts[2]}`;
  let name: string;
  try {
    // Discord describes a webhook to whoever has its URL, and posts nothing.
    const res = await fetch(url, { redirect: "manual", signal: AbortSignal.timeout(TIMEOUT_MS) });
    if (!res.ok) {
      await discard(res);
      return isGone(res.status)
        ? error(400, "Discord does not know this webhook. Copy its URL again.")
        : error(502, `Discord answered with error ${res.status}. Try again.`);
    }
    const found: unknown = await res.json();
    name = isObject(found) && typeof found["name"] === "string" ? found["name"].slice(0, MAX_NAME) : "Discord";
  } catch {
    return error(502, "Discord could not be reached. Try again.");
  }
  return connectTo({ url, name }, env, ctx, op);
}

async function connectTo(place: Place, env: Env, ctx: ExecutionContext, op: Operator): Promise<Response> {
  await env.CONFIG.put(PLACE_KEY, JSON.stringify(place));
  await forget(env);
  await record(env, ctx, op, "alerts.connect", null, { to: "channel" in place ? "channel" : "webhook" });
  return state(env);
}

const NO_BOT = "The Discord bot is not set up. The cloud README says how.";

async function connectChannel(request: Request, env: Env, ctx: ExecutionContext, op: Operator): Promise<Response> {
  const bot = botOf(env);
  if (!bot) return error(409, NO_BOT);
  const body = await jsonBody(request, MAX_BODY);
  const given = isObject(body) ? body["channel"] : undefined;
  const found = await findChannel(bot, typeof given === "string" ? given : "");
  return typeof found === "string" ? error(400, found) : connectTo(found, env, ctx, op);
}

async function link(env: Env, op: Operator): Promise<Response> {
  const bot = botOf(env);
  if (!bot || !env.ADMIN_URL) return error(409, NO_BOT);
  if (op.login === null) return error(400, "Link your account from the admin panel.");
  return Response.json({ url: await startLink(env, bot, op.login) });
}

async function linked(request: Request, env: Env, ctx: ExecutionContext, op: Operator): Promise<Response> {
  const bot = botOf(env);
  if (!bot) return error(409, NO_BOT);
  const body = await jsonBody(request, MAX_BODY);
  if (op.login === null || !isObject(body) || typeof body["code"] !== "string" || typeof body["state"] !== "string") {
    return error(400, "expected { code, state } from an operator");
  }
  const why = await finishLink(env, bot, op.login, body["code"], body["state"]);
  if (why !== null) return error(400, why);
  await record(env, ctx, op, "alerts.operator.link", null);
  return state(env);
}

async function removeOperator(env: Env, ctx: ExecutionContext, op: Operator, discordId: string): Promise<Response> {
  const email = await unlink(env, discordId);
  if (email === null) return error(404, "This Discord account is not linked.");
  await record(env, ctx, op, "alerts.operator.unlink", null, { email });
  return state(env);
}

async function disconnect(env: Env, ctx: ExecutionContext, op: Operator): Promise<Response> {
  await env.CONFIG.delete(PLACE_KEY);
  await forget(env);
  await record(env, ctx, op, "alerts.disconnect", null);
  return new Response(null, { status: 204 });
}

/// Drops what is known about the place before: its last failure, and which
/// cloud alerts it was sent, so a new channel hears of one that is still on.
async function forget(env: Env): Promise<void> {
  const sent = await env.CONFIG.list({ prefix: SENT_PREFIX });
  await Promise.all([FAILED_KEY, ...sent.keys.map((k) => k.name)].map((key) => env.CONFIG.delete(key)));
}

async function test(env: Env): Promise<Response> {
  const to = await discord(env);
  if (!to) return error(409, "Discord is not connected.");
  await to.post({ title: "Test from the admin panel", text: "Alerts reach this channel.", page: "/alerts", tone: "quiet" });
  return state(env);
}

async function setKinds(request: Request, env: Env, ctx: ExecutionContext, op: Operator): Promise<Response> {
  const body = await jsonBody(request, MAX_BODY);
  const given = isObject(body) ? Object.entries(body) : [];
  if (given.length === 0 || given.some(([k, v]) => !(ALERT_KINDS as readonly string[]).includes(k) || typeof v !== "boolean")) {
    return error(400, `expected true or false for any of ${ALERT_KINDS.join(", ")}`);
  }
  await env.CONFIG.put(KINDS_KEY, JSON.stringify({ ...(await readKinds(env)), ...body as Partial<Kinds> }));
  const named = (on: boolean) => given.filter(([, v]) => v === on).map(([k]) => k).join(", ") || null;
  await record(env, ctx, op, "alerts.kinds", null, { on: named(true), off: named(false) });
  return state(env);
}
