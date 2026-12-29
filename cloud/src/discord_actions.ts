// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The buttons on the bot's alerts (discord_alerts.ts), which decide without
// the admin panel:
//
//   POST /discord/interactions  → Discord calls it for each press and each
//                                 dialog sent, and shows what it answers
//
// This is a second way to the operator's side, so a press counts only when
// - Discord signed it, a short while ago;
// - it comes from the channel that is connected now;
// - the person's Discord account is linked to an operator (discord_bot.ts);
// - what it decides is still open. A card can be older than a decision made
//   in the panel, and pressing it must not undo that.
//
// Discord waits 3 seconds for an answer, and a store can take longer. So a
// decision that asks App Store Connect is answered at once, and the card
// changes when it is made.
//
// Admitting, declining, pulling and removing open a dialog first. Admitting's shows the
// sign-up's email, which stays out of the channel: a dialog is seen only by
// whoever pressed. Each decision is in the admin log
// under the operator's email, as made in Discord.
//
// https://docs.discord.com/developers/interactions/receiving-and-responding

import { DECLINE_COOLDOWN_DAYS, decideAccess, kindOf } from "./access_requests";
import type { Operator } from "./admin_log";
import { closeArtifactReports, removeReported } from "./artifact_reports";
import { SHARE_ID } from "./artifact_shares";
import { INVITE_IN, decideBeta, isPlatform, pendingEmail, storeConnected, type Platform } from "./beta";
import { ACTION_ROW, IS_COMPONENTS_V2, TEXT, connectedChannel, linkButton, panelUrl, plain } from "./discord_alerts";
import { finishPress, operatorOf } from "./discord_bot";
import { StoreError } from "./stores/app_store";
import { report } from "./telemetry";
import { NUMERIC_ID, bodyText, error, isObject, now, utf8, type Env } from "./util";
import { MAX_TEXT, VERSION, WIDGET_ID, closeReports, pullReported } from "./widgets";

const PATH = "/discord/interactions";
/// A press carries the whole message it was on.
const MAX_BODY = 256 * 1024;
/// How old a signed request may be, so one that leaked can't be sent again later.
const MAX_AGE = 300;
/// The longest `decided_by` the tables take (migrations/0010 and on).
const MAX_BY = 100;

// Discord's numbers for what it sends and for what it is answered.
const PING = 1;
const PRESS = 3;
const DIALOG_SENT = 5;
const PONG = 1;
const REPLY = 4;
const UPDATE_LATER = 6;
const UPDATE_CARD = 7;
const OPEN_DIALOG = 9;
const ONLY_THEM = 1 << 6;
const LABEL = 18;
const TEXT_INPUT = 4;
const PARAGRAPH = 2;

const GREEN = 0x3fb950;
const GRAY = 0xa3a3a3;

type Json = Record<string, unknown>;

/// Answers Discord, or null when the path is not its.
export async function discordInteractions(request: Request, env: Env, url: URL, ctx: ExecutionContext): Promise<Response | null> {
  if (url.pathname !== PATH || request.method !== "POST") return null;
  const key = env.DISCORD_PUBLIC_KEY;
  if (!key) return error(404, "not found");
  const body = await bodyText(request, MAX_BODY);
  // Discord checks now and then that a wrong signature gets a 401.
  if (body === null || !(await signedByDiscord(request, body, key))) return error(401, "the signature is not valid");
  const sent = JSON.parse(body) as Json;
  if (sent["type"] === PING) return Response.json({ type: PONG });
  return Response.json(await answer(sent, env, ctx));
}

async function signedByDiscord(request: Request, body: string, key: string): Promise<boolean> {
  const signature = unhex(request.headers.get("X-Signature-Ed25519") ?? "", 64);
  const timestamp = request.headers.get("X-Signature-Timestamp") ?? "";
  const raw = unhex(key.trim(), 32);
  if (!signature || !raw || !/^\d{1,12}$/.test(timestamp) || Math.abs(now() - Number(timestamp)) > MAX_AGE) return false;
  const publicKey = await crypto.subtle.importKey("raw", raw, "Ed25519", false, ["verify"]);
  return crypto.subtle.verify("Ed25519", publicKey, signature, utf8(timestamp + body));
}

function unhex(text: string, bytes: number): Uint8Array<ArrayBuffer> | null {
  if (text.length !== bytes * 2 || !/^[0-9a-f]+$/i.test(text)) return null;
  return Uint8Array.from({ length: bytes }, (_, i) => parseInt(text.slice(i * 2, i * 2 + 2), 16));
}

async function answer(sent: Json, env: Env, ctx: ExecutionContext): Promise<object> {
  const user = field(field(sent, "member"), "user") ?? field(sent, "user");
  const operator = typeof user?.["id"] === "string" ? await operatorOf(env, user["id"]) : null;
  if (!operator) {
    const page = panelUrl(env, "/alerts");
    return reply(`Your Discord account is not linked to an operator. Link it on the ${page ? `[Alerts page](<${page}>)` : "Alerts page"} of the admin panel.`);
  }
  if (sent["channel_id"] !== (await connectedChannel(env))) return reply("The alerts have moved to another channel. Decide there or in the admin panel.");

  const data = field(sent, "data");
  const id = String(data?.["custom_id"] ?? "");
  const [action = "", subject = "", rest = ""] = id.split(":");
  const dialogSent = sent["type"] === DIALOG_SENT;
  if (sent["type"] !== PRESS && !dialogSent) return unknown();
  const email = operator.email;
  const op: Operator = { id: null, login: email, via: "discord" };
  const by = email.length <= MAX_BY ? email : email.slice(0, email.indexOf("@"));
  const name = plain(operator.name);
  const already = () => updated(sent, env, "Already decided. Nothing was changed.", GRAY);
  const settled = (changed: boolean, what: string, color = GREEN) => (changed ? updated(sent, env, `${what} by ${name}`, color) : already());

  const closed = (reports: number) => settled(reports > 0, reports === 1 ? "Report closed" : `${reports} reports closed`);

  const decide = async (platform: Platform, decision: "admit" | "decline"): Promise<object> => {
    const make = async () => {
      const changed = await decideBeta(env, ctx, Number(rest), platform, decision, by, op, true);
      return decision === "admit" ? settled(changed, "Admitted") : settled(changed, "Declined", GRAY);
    };
    if (!storeConnected(env, platform)) return make();
    ctx.waitUntil(finish(sent, make));
    return { type: UPDATE_LATER };
  };

  switch (action) {
    case "access.grant":
    case "access.decline": {
      const kind = kindOf(subject);
      if (!kind || !NUMERIC_ID.test(rest)) return unknown();
      const grant = action === "access.grant";
      if (!grant && !dialogSent) return declineDialog(id, "Decline this request?", "ask");
      const changed = await decideAccess(env, ctx, kind, Number(rest), grant ? "grant" : "decline", by, op, true);
      return grant ? settled(changed, "Approved") : settled(changed, "Declined", GRAY);
    }
    case "beta.decline": {
      if (!isPlatform(subject) || !NUMERIC_ID.test(rest)) return unknown();
      if (!dialogSent) return declineDialog(id, "Decline this sign-up?", "sign up");
      return decide(subject, "decline");
    }
    case "beta.admit": {
      if (!isPlatform(subject) || !NUMERIC_ID.test(rest)) return unknown();
      if (!dialogSent) {
        const email = await pendingEmail(env, Number(rest), subject);
        if (email === null) return already();
        return admitDialog(id, email, storeConnected(env, subject) ? null : INVITE_IN[subject]);
      }
      return decide(subject, "admit");
    }
    case "artifact.close":
    case "artifact.remove": {
      if (!SHARE_ID.test(subject)) return unknown();
      if (action === "artifact.close") return closed(await closeArtifactReports(env, ctx, op, subject));
      if (!dialogSent) return removeDialog(id);
      return settled(await removeReported(env, ctx, op, subject), "Artifact removed");
    }
    case "reports.close":
    case "version.pull": {
      if (!WIDGET_ID.test(subject) || !VERSION.test(rest)) return unknown();
      if (action === "reports.close") return closed(await closeReports(env, ctx, op, subject, rest));
      if (!dialogSent) return pullDialog(id, rest);
      const reason = typed(data).trim();
      if (reason === "" || reason.length > MAX_TEXT) return reply("Pulling a version needs a reason. Nothing was changed.");
      return settled(await pullReported(env, ctx, op, subject, rest, reason), "Version pulled");
    }
  }
  return unknown();
}

/// Makes a decision after the answer: the card shows it, or whoever pressed
/// reads why it was not made.
async function finish(sent: Json, make: () => Promise<{ data: object }>): Promise<void> {
  const app = String(sent["application_id"] ?? "");
  const token = String(sent["token"] ?? "");
  try {
    await finishPress(app, token, "card", (await make()).data);
  } catch (e) {
    if (!(e instanceof StoreError)) report("a decision made in Discord failed", e);
    const why = e instanceof StoreError ? `${plain(e.message)} The sign-up was not decided.` : "Something went wrong. Look at the sign-up in the admin panel.";
    await finishPress(app, token, "message", reply(why).data);
  }
}

function unknown(): object {
  return reply("This button no longer works. Decide in the admin panel.");
}

/// A message only the person who pressed sees.
function reply(content: string): { type: number; data: object } {
  return { type: REPLY, data: { flags: ONLY_THEM, content, allowed_mentions: { parse: [] } } };
}

/// The dialog's own ID is the button's, so what comes back says what to do.
function declineDialog(id: string, title: string, again: string): object {
  const content = `They can ${again} again in ${DECLINE_COOLDOWN_DAYS} days.`;
  return { type: OPEN_DIALOG, data: { custom_id: id, title, components: [{ type: TEXT, content }] } };
}

/// `where` is the store to add the tester in by hand, or null when admitting
/// does that.
function admitDialog(id: string, email: string, where: string | null): object {
  const who = `**${plain(email)}**`;
  const content = where
    ? `Add ${who} as a tester in ${where} first. Admitting tells them the invite is on its way.`
    : `Admitting adds ${who} to the TestFlight group, and Apple sends the invite.`;
  return { type: OPEN_DIALOG, data: { custom_id: id, title: "Admit this sign-up?", components: [{ type: TEXT, content }] } };
}

function removeDialog(id: string): object {
  const content = "Its link stops working for everyone. This can't be undone.";
  return { type: OPEN_DIALOG, data: { custom_id: id, title: "Remove this artifact?", components: [{ type: TEXT, content }] } };
}

function pullDialog(id: string, version: string): object {
  const input = { type: TEXT_INPUT, custom_id: "reason", style: PARAGRAPH, min_length: 1, max_length: MAX_TEXT, required: true };
  return {
    type: OPEN_DIALOG,
    data: {
      custom_id: id,
      title: "Pull this version?",
      components: [
        { type: TEXT, content: `Version ${plain(version)} stops for everyone who has it, and its reports are closed.` },
        { type: LABEL, label: "Reason", description: "People who have the widget read it.", component: input },
      ],
    },
  };
}

/// What was typed in the one text input of a dialog.
function typed(data: Json | null): string {
  const parts = Array.isArray(data?.["components"]) ? (data["components"] as unknown[]) : [];
  const value = parts.map((p) => (isObject(p) ? field(p, "component")?.["value"] : undefined)).find((v) => typeof v === "string");
  return typeof value === "string" ? value : "";
}

/// The card as it was, with what became of it in place of its buttons.
function updated(sent: Json, env: Env, outcome: string, color: number): { type: number; data: object } {
  const components = field(sent, "message")?.["components"];
  const card = Array.isArray(components) && isObject(components[0]) ? components[0] : {};
  const parts = Array.isArray(card["components"]) ? (card["components"] as unknown[]).filter((c) => isObject(c) && c["type"] !== ACTION_ROW) : [];
  const url = panelUrl(env, page(sent));
  return {
    type: UPDATE_CARD,
    data: {
      flags: IS_COMPONENTS_V2,
      components: [
        {
          ...card,
          accent_color: color,
          components: [...parts, { type: TEXT, content: `**${outcome}**` }, ...(url ? [{ type: ACTION_ROW, components: [linkButton(url)] }] : [])],
        },
      ],
      allowed_mentions: { parse: [] },
    },
  };
}

/// The panel's page for what a button decides.
function page(sent: Json): string {
  const [action = "", subject = ""] = String(field(sent, "data")?.["custom_id"] ?? "").split(":");
  if (action.startsWith("access.")) return `/${subject}`;
  if (action.startsWith("artifact.")) return "/artifact-reports";
  return action.startsWith("beta.") ? "/beta" : "/widgets";
}

function field(of: Json | null, name: string): Json | null {
  const value = of?.[name];
  return isObject(value) ? value : null;
}
