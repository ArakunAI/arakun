// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Live events for clients, so they need not poll: a SQLite-backed Durable
// Object named `team:<team_id>` for what happens in a team, and `user:<id>`
// for what happens to one account. Only metadata goes out: that a channel
// is at some seq, or that a list changed and is worth reading again. Never a
// body, a name or who did it; the client reads those through the usual
// endpoints, with their checks.
//
// A team's object also keeps the newest seq of each of its channels, so
// `GET /teams/<id>/unread` is one call rather than one per channel. Each
// channel reports its head after every stored message (channel.ts).
//
// Only the Worker reaches it, as with Channel: it checks the session, Teams
// access and the membership, then opens the socket here with the trusted
// headers below. Sockets hibernate between events.

import { DurableObject } from "cloudflare:workers";
import { retryingEnv } from "./d1_retry";
import { teamPhones, tellPhones } from "./phone_push";
import { error, now, type Env } from "./util";
import { transferOp, type TransferOp } from "./transfer";
import { guardClass, report } from "./telemetry";

/// Headers only the Worker sets, on a request it builds from scratch.
export const EVENTS_TRUSTED = {
  accountId: "X-Events-Account-Id",
  /// Set for a team's stream, absent for a user's.
  teamId: "X-Events-Team-Id",
  /// The SHA-256 the sessions table keys on, never the session token itself.
  session: "X-Events-Session-Hash",
} as const;

/// What a team's `changed` event can name: the team itself (its epochs), its
/// members and their roles, channels, open invites, pending requests,
/// envelopes, and its members' devices.
export type TeamChange =
  | "team"
  | "members"
  | "channels"
  | "invites"
  | "pending"
  | "envelopes"
  | "devices";
/// What a user's `changed` event can name: their teams, invites to them
/// (and teams they muted), their own requests to join, and their devices.
export type UserChange = "teams" | "invites" | "pending" | "devices";

export interface Head {
  channel_id: string;
  seq: number;
  at: number;
}

/// Who is on a socket, kept on it across hibernation.
interface Who {
  accountId: number;
  /// Absent on a user's stream.
  teamId?: string;
  session: string;
  /// Until when the last check holds: the session's expiry, or RECHECK after
  /// the check, whichever comes first.
  until: number;
}

/// How long a check of a socket's session, block and membership holds. A
/// removal closes the user's sockets at once; a logout, a block or an expiry
/// is noticed within this. What a stale socket could hear is metadata only.
const RECHECK = 60;
/// How often, while sockets are open, the alarm checks them all, so one
/// whose session ended or whose user was blocked closes even when nothing
/// is sent. Slower than RECHECK: an idle socket hears nothing anyway.
const SWEEP = 5 * 60;
/// How long after telling a member's phones about a channel the next message
/// there stays quiet for them: a busy channel is one notice, not one per
/// message. The phone replaces the shown notice with the newer one anyway.
const PUSH_QUIET = 2 * 60;
const CLOSE_FORBIDDEN = 4403;
/// The check could not run: the client opens a new socket and reads again.
const CLOSE_RECONNECT = 4503;

export class Events extends DurableObject<Env> {
  private sql: SqlStorage;
  /// Kicks per user, so a socket admitted while its user was being removed
  /// is refused. Only read during an admission, which keeps the object awake.
  private kicks = new Map<number, number>();

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, retryingEnv(env));
    this.sql = ctx.storage.sql;
    // Only a team's object fills it.
    this.sql.exec(
      "CREATE TABLE IF NOT EXISTS heads (channel_id TEXT PRIMARY KEY, seq INTEGER NOT NULL, at INTEGER NOT NULL) WITHOUT ROWID",
    );
    // When a member's phones last heard of a channel, for PUSH_QUIET.
    this.sql.exec(
      "CREATE TABLE IF NOT EXISTS pushed (channel_id TEXT NOT NULL, account_id INTEGER NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (channel_id, account_id)) WITHOUT ROWID",
    );
    // A client may ping to keep its connection up; the runtime answers
    // without waking the object.
    ctx.setWebSocketAutoResponse(
      new WebSocketRequestResponsePair("ping", "pong"),
    );
  }

  /// Copies this object to another Cloudflare account (transfer.ts).
  transfer(op: TransferOp): Promise<unknown> {
    return transferOp(this.ctx.storage, op);
  }

  /// Opens a socket. Only the Worker calls this, after its checks.
  override async fetch(request: Request): Promise<Response> {
    if (request.headers.get("Upgrade")?.toLowerCase() !== "websocket")
      return error(426, "expected a WebSocket upgrade");
    const h = request.headers;
    const accountId = Number(h.get(EVENTS_TRUSTED.accountId));
    const session = h.get(EVENTS_TRUSTED.session) ?? "";
    const teamId = h.get(EVENTS_TRUSTED.teamId) ?? undefined;
    if (!Number.isSafeInteger(accountId) || accountId <= 0 || !session)
      return error(500, "internal error");
    // The Worker checked the membership before it called here, but a removal
    // can commit and kick in between, before this socket exists. So check
    // again, and refuse if a kick for this user ran while we checked.
    const kicks = this.kicks.get(accountId) ?? 0;
    const expires = (await this.allowed(teamId, [session])).get(session) ?? 0;
    if (expires <= now() || (this.kicks.get(accountId) ?? 0) !== kicks)
      return error(404, "not found");
    const pair = new WebSocketPair();
    const [client, server] = [pair[0], pair[1]];
    // The tag lets a removal find one user's sockets.
    this.ctx.acceptWebSocket(server, [`u:${accountId}`]);
    const who: Who = {
      accountId,
      session,
      until: Math.min(expires, now() + RECHECK),
      ...(teamId ? { teamId } : {}),
    };
    server.serializeAttachment(who);
    if ((await this.ctx.storage.getAlarm()) === null)
      await this.ctx.storage.setAlarm(Date.now() + SWEEP * 1000);
    return new Response(null, { status: 101, webSocket: client });
  }

  /// A channel's newest seq. Seqs only go up, so an older report than the
  /// one kept changes nothing and tells nobody. `sent` comes with a report
  /// right after a message: the members' phones hear of it too, but not the
  /// sender's.
  async head(
    channelId: string,
    seq: number,
    at: number,
    sent?: { teamId: string; from: number },
  ): Promise<void> {
    const written = this.sql.exec(
      `INSERT INTO heads (channel_id, seq, at) VALUES (?1, ?2, ?3)
       ON CONFLICT (channel_id) DO UPDATE SET seq = excluded.seq, at = excluded.at WHERE excluded.seq > heads.seq`,
      channelId,
      seq,
      at,
    ).rowsWritten;
    if (written === 0) return;
    await this.broadcast({ type: "head", channel_id: channelId, seq, at });
    if (sent)
      this.ctx.waitUntil(this.push(sent.teamId, channelId, seq, sent.from));
  }

  /// Tells the phones of members who have not heard of this channel in
  /// PUSH_QUIET. Not the sender's, and not those of a member with a socket
  /// open here: a computer of theirs is on, hears this, and tells their
  /// phone itself, with the message in it.
  private async push(
    teamId: string,
    channelId: string,
    seq: number,
    from: number,
  ): Promise<void> {
    const quiet = () => {
      this.sql.exec("DELETE FROM pushed WHERE at <= ?", now() - PUSH_QUIET);
      const skip = new Set([from]);
      for (const r of this.sql.exec<{ account_id: number }>(
        "SELECT account_id FROM pushed WHERE channel_id = ?",
        channelId,
      ))
        skip.add(r.account_id);
      for (const ws of this.ctx.getWebSockets()) {
        const who = ws.readyState === WebSocket.OPEN ? this.who(ws) : null;
        if (who) skip.add(who.accountId);
      }
      return skip;
    };
    try {
      const found = await teamPhones(this.env, teamId, [...quiet()]);
      // Again after the read, without an await before the rows below, so
      // two messages in a row tell a phone once.
      const skip = quiet();
      const phones = found.filter((p) => !skip.has(p.account_id));
      if (phones.length === 0) return;
      const t = now();
      for (const id of new Set(phones.map((p) => p.account_id))) {
        this.sql.exec(
          "INSERT OR REPLACE INTO pushed (channel_id, account_id, at) VALUES (?, ?, ?)",
          channelId,
          id,
          t,
        );
      }
      const reached = await tellPhones(
        this.env,
        phones,
        teamId,
        channelId,
        seq,
      );
      // A member none of whose phones took it stays unquiet, so the next
      // message tries again. Only this push's rows: a newer one may have
      // marked the member since.
      for (const id of new Set(phones.map((p) => p.account_id))) {
        if (!reached.has(id))
          this.sql.exec(
            "DELETE FROM pushed WHERE channel_id = ? AND account_id = ? AND at = ?",
            channelId,
            id,
            t,
          );
      }
    } catch (e) {
      // A lost notice: the phone still reads the channel when it opens.
      report("phone push failed", e);
    }
  }

  /// The heads kept, of every channel that reported one.
  heads(): Head[] {
    return this.sql
      .exec<{ channel_id: string; seq: number; at: number }>(
        "SELECT channel_id, seq, at FROM heads",
      )
      .toArray();
  }

  /// Heads read from the channels themselves, for channels that never
  /// reported one (their last message is older than this object). Kept
  /// without telling anyone: nothing new happened.
  seed(heads: Head[]): void {
    for (const h of heads) {
      this.sql.exec(
        `INSERT INTO heads (channel_id, seq, at) VALUES (?1, ?2, ?3)
         ON CONFLICT (channel_id) DO UPDATE SET seq = excluded.seq, at = excluded.at WHERE excluded.seq > heads.seq`,
        h.channel_id,
        h.seq,
        h.at,
      );
    }
  }

  /// Tells every socket that these lists changed, so it reads them again.
  async changed(what: string[]): Promise<void> {
    if (what.length > 0) await this.broadcast({ type: "changed", what });
  }

  /// Closes every socket and forgets what the object keeps, for an account
  /// or a team that is deleted.
  async wipe(): Promise<void> {
    for (const ws of this.ctx.getWebSockets())
      this.close(ws, CLOSE_FORBIDDEN, "deleted");
    await this.ctx.storage.deleteAlarm();
    await this.ctx.storage.deleteAll();
  }

  /// Closes a removed member's sockets on a team's stream; answers how many
  /// there were.
  kick(accountId: number): number {
    this.kicks.set(accountId, (this.kicks.get(accountId) ?? 0) + 1);
    const sockets = this.ctx.getWebSockets(`u:${accountId}`);
    for (const ws of sockets)
      this.close(ws, CLOSE_FORBIDDEN, "removed from the team");
    return sockets.length;
  }

  /// Checks every socket whose check is due, and comes back while any is open.
  override async alarm(): Promise<void> {
    await this.check();
    if (this.ctx.getWebSockets().length > 0)
      await this.ctx.storage.setAlarm(Date.now() + SWEEP * 1000);
  }

  /// Clients have nothing to say here but a ping, which the runtime answers.
  override async webSocketMessage(): Promise<void> {}

  override async webSocketError(ws: WebSocket): Promise<void> {
    this.close(ws, 1011, "error");
  }

  /// Sends a frame to every open socket whose check still holds, after
  /// checking the ones that are due.
  private async broadcast(frame: object): Promise<void> {
    await this.check();
    const out = JSON.stringify(frame);
    for (const ws of this.ctx.getWebSockets()) {
      if (
        ws.readyState !== WebSocket.OPEN ||
        (this.who(ws)?.until ?? 0) <= now()
      )
        continue;
      try {
        ws.send(out);
      } catch {
        // closing
      }
    }
  }

  /// Checks again the sockets whose check is due, in one D1 read: one that
  /// fails it is closed, and when the read itself fails they are closed with
  /// a code that tells the client to open a new one.
  private async check(): Promise<void> {
    const open = this.ctx
      .getWebSockets()
      .filter((ws) => ws.readyState === WebSocket.OPEN);
    const t = now();
    const due = open.filter((ws) => (this.who(ws)?.until ?? 0) <= t);
    if (due.length > 0) {
      const first = this.who(due[0]!);
      let allowed: Map<string, number> | null = null;
      try {
        allowed = await this.allowed(first?.teamId, [
          ...new Set(due.map((ws) => this.who(ws)?.session ?? "")),
        ]);
      } catch (e) {
        report("events check failed", e);
      }
      const t2 = now();
      for (const ws of due) {
        const who = this.who(ws);
        const expires = who ? (allowed?.get(who.session) ?? 0) : 0;
        if (!who || allowed === null)
          this.close(ws, CLOSE_RECONNECT, "reconnect and read again");
        else if (expires <= t2)
          this.close(ws, CLOSE_FORBIDDEN, "not allowed any more");
        else
          ws.serializeAttachment({
            ...who,
            until: Math.min(expires, t2 + RECHECK),
          });
      }
    }
  }

  private who(ws: WebSocket): Who | null {
    return ws.deserializeAttachment() as Who | null;
  }

  /// Which of these sessions may still hear this object, each with when it
  /// ends: on a team's stream, sessions of a member of the team; on a user's,
  /// any live session. Either way, of an account that is not blocked.
  /// Membership gives Teams access by itself (TEAMS_ACCESS), so the flag is
  /// not read; a user who loses Teams access otherwise still hears that their
  /// own lists changed until the socket closes, which tells them nothing.
  private async allowed(
    teamId: string | undefined,
    sessions: string[],
  ): Promise<Map<string, number>> {
    const query = teamId
      ? `SELECT s.token_hash, s.expires_at FROM sessions s
         JOIN members m ON m.account_id = s.account_id AND m.team_id = ?2
         JOIN accounts u ON u.id = s.account_id AND u.blocked_at IS NULL
         WHERE s.token_hash IN (SELECT value FROM json_each(?1))`
      : `SELECT s.token_hash, s.expires_at FROM sessions s
         JOIN accounts u ON u.id = s.account_id AND u.blocked_at IS NULL
         WHERE s.token_hash IN (SELECT value FROM json_each(?1))`;
    const stmt = this.env.DB.prepare(query);
    const { results } = await (
      teamId
        ? stmt.bind(JSON.stringify(sessions), teamId)
        : stmt.bind(JSON.stringify(sessions))
    ).all<{
      token_hash: string;
      expires_at: number;
    }>();
    return new Map(results.map((r) => [r.token_hash, r.expires_at]));
  }

  private close(ws: WebSocket, code: number, reason: string): void {
    try {
      ws.close(code, reason);
    } catch {
      // already gone
    }
  }
}

guardClass(Events, "events");
