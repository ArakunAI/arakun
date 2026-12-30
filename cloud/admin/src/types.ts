// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The JSON the panel reads, field for field as the Workers write it:
// /api/me from worker/index.ts, the rest from the cloud Worker's
// src/admin_lists.ts, src/admin_log.ts, src/access_requests.ts, src/beta.ts and
// src/admin.ts.
// Times are Unix seconds.

/// GET /api/me
export interface Me {
  /// The email Cloudflare Access signed the operator in with. Operators need
  /// no account.
  email: string;
}

/// A row of GET /admin/users. `login` is empty for an account the operator
/// set up before it first signed in.
export interface UserRow {
  account_id: number;
  /// The GitHub user linked to it, for the avatar; null without one.
  github_id: number | null;
  login: string;
  plan: string;
  blocked_at: number | null;
  blocked_reason: string | null;
  created_at: number;
  last_seen_at: number;
  /// How many machines it has registered.
  machines: number;
  flags: string[];
}

/// GET /admin/users?q=&after=&limit=
export interface UserPage {
  users: UserRow[];
  /// The `after` cursor of the next page, or null on the last.
  next: string | null;
}

/// A signed-in device of one account, in GET /admin/users/<id>.
export interface SessionRow {
  id: string;
  name: string;
  kind: string;
  created_at: number;
  last_used_at: number;
  expires_at: number;
  /// Set only for a cloud machine's own session.
  machine_label: string | null;
}

/// A row of GET /admin/machines.
export interface MachineRow {
  label: string;
  account_id: number;
  github_id: number | null;
  login: string;
  name: string;
  kind: "app" | "server";
  created_at: number;
  last_seen_at: number;
}

/// GET /admin/users/<id>. A 404 means the database has no such account.
export interface UserDetail {
  user: UserRow & { email: string | null };
  sessions: SessionRow[];
  machines: Omit<MachineRow, "account_id" | "github_id" | "login">[];
  cloud_request: AccessRequest | null;
  teams_request: AccessRequest | null;
  artifacts_request: AccessRequest | null;
  /// Set while an operator keeps the account's cloud machines stopped.
  cloud_hold: CloudHold | null;
  notices: NoticeRow[];
}

export interface CloudHold {
  reason: string | null;
  held_at: number;
}

/// A row of GET /admin/cloud/machines: `listAllMachines` in cloud/src/cloud_machines.ts.
export interface CloudMachineRow {
  label: string;
  account_id: number;
  login: string;
  name: string;
  created_at: number;
  /// What the owner's cloud machines used of the allowance this UTC month, in
  /// milliseconds: the time awake, times the rate of the size.
  month_ms: number;
  running: boolean;
  /// The size its next start uses, and the one it runs at (`SIZES` in
  /// cloud/src/cloud_size.ts). Null when it sleeps or its object did not say.
  size: string | null;
  running_size: string | null;
  /// Whether its disk is saved, so it can wake where it left off.
  snapshot: boolean;
  /// Why it may not run (`held`, `stopped_all`, a budget limit), or null.
  stopped: string | null;
}

/// GET /admin/cloud/stop: the switch that stops every cloud machine.
export interface CloudStop {
  stopped: boolean;
  reason: string | null;
}

/// PUT /admin/cloud/stop and PUT /admin/users/<id>/cloud/stop: how many stopped at once.
export interface StoppedAnswer {
  machines: number;
}

/// What an account can ask for: the first segment of its admin paths.
export type AccessKind = "cloud" | "teams" | "artifacts";

/// A row of GET /admin/<kind>/requests, and the answer of a grant or a decline:
/// `requestJson` in cloud/src/access_requests.ts.
export interface AccessRequest {
  account_id: number;
  github_id: number | null;
  login: string;
  status: "pending" | "granted" | "declined";
  reason: string | null;
  requested_at: number;
  decided_at: number | null;
  decided_by: string | null;
  /// When a declined account may ask again; null otherwise.
  retry_at: number | null;
  /// The kind's flag.
  has_flag: boolean;
  /// The flag, or for Teams a team that took the account in.
  has_access: boolean;
  blocked: boolean;
  /// What GitHub said about the account when it asked. Null where it did not say.
  github: {
    login: string;
    created_at: number | null;
    age_days: number | null;
    public_repos: number | null;
    followers: number | null;
    following: number | null;
  };
}

export type BetaPlatform = "ios" | "android";

/// A row of GET /admin/beta/signups, and the answer of an admit or a decline:
/// `signupJson` in cloud/src/beta.ts.
export interface BetaSignup {
  account_id: number;
  github_id: number | null;
  login: string;
  platform: BetaPlatform;
  /// The address to add as a tester: an Apple ID or a Google account.
  email: string;
  status: "pending" | "admitted" | "declined";
  requested_at: number;
  decided_at: number | null;
  decided_by: string | null;
  /// When a declined account may sign up again; null otherwise.
  retry_at: number | null;
  /// When the store last took the tester or sent the invite again; null when
  /// they were added by hand.
  invited_at: number | null;
  /// Why the last try to send the invite again failed; null once one is sent.
  invite_error: string | null;
  blocked: boolean;
  /// What GitHub said about the account when it signed up. Null where it did not say.
  github: {
    login: string;
    created_at: number | null;
    age_days: number | null;
    public_repos: number | null;
    followers: number | null;
    following: number | null;
  };
}

/// GET /admin/beta/stores: whether the Worker can change that store's testers.
export type BetaStores = Record<BetaPlatform, boolean>;

/// A row of GET /admin/notices (an array) and of a user's notices.
export interface NoticeRow {
  id: string;
  /// Null for a notice to everyone.
  account_id: number | null;
  login: string | null;
  text: string;
  url: string | null;
  created_at: number;
  expires_at: number | null;
  /// How many accounts marked it read.
  reads: number;
}

export type LogAction =
  | "account.create"
  | "account.delete"
  | "flag.grant"
  | "flag.revoke"
  | "sessions.close"
  | "block"
  | "unblock"
  | "plan.set"
  | "notice.create"
  | "notice.delete"
  | "cloud.grant"
  | "cloud.decline"
  | "teams.grant"
  | "teams.decline"
  | "artifacts.grant"
  | "artifacts.decline"
  | "artifacts.share.remove"
  | "artifacts.report.close"
  | "cloud.machine.sleep"
  | "cloud.stop_all"
  | "cloud.resume_all"
  | "cloud.hold"
  | "cloud.release"
  | "beta.admit"
  | "beta.decline"
  | "beta.invite"
  | "operator.totp.add"
  | "operator.totp.replace"
  | "operator.totp.reset"
  | "widget.list"
  | "widget.pull"
  | "widget.unpull"
  | "widget.report.close"
  | "alerts.connect"
  | "alerts.disconnect"
  | "alerts.kinds"
  | "alerts.operator.link"
  | "alerts.operator.unlink";

/// A row of GET /admin/log.
export interface LogEntry {
  id: number;
  at: number;
  /// Both null for a change made with the secret alone (curl).
  operator_id: number | null;
  operator_login: string | null;
  action: LogAction;
  account_id: number | null;
  login: string | null;
  detail: Record<string, string | number | null> | null;
}

/// GET /admin/log?account_id=&before=&limit=
export interface LogPage {
  entries: LogEntry[];
  /// The `before` of the next page, or null on the last.
  next: number | null;
}

export type AlertKind = "access" | "beta" | "widgets" | "artifacts" | "cloud" | "reminder";

/// A Discord account an operator linked as theirs.
export interface DiscordOperator {
  discord_id: string;
  name: string;
  email: string;
  linked_at: number;
}

/// GET /admin/alerts: `state` in cloud/src/discord_alerts.ts. Never the webhook's URL.
export interface Alerts {
  /// Where the alerts go: a channel the bot posts in, a webhook, or neither.
  channel: { name: string } | null;
  webhook: { name: string } | null;
  /// Discord's page that adds the bot to a server; null when no bot is set up.
  bot: { invite: string } | null;
  operators: DiscordOperator[];
  /// The last post, when it failed: `why` is a sentence to show.
  failed: { at: number; why: string } | null;
  kinds: Record<AlertKind, boolean>;
}

/// GET /admin/plans: `free` first.
export interface Plans {
  plans: string[];
}

/// PUT and DELETE /admin/users/<id>/flags/<flag>: the flags after the change.
export interface FlagsAnswer {
  account_id: number;
  flags: string[];
}

/// DELETE /admin/users/<id>/sessions
export interface ClosedAnswer {
  account_id: number;
  closed: number;
}

/// PUT /admin/github/<github_id>: the account of a GitHub user, made if it had none.
export interface GitHubAccount {
  account_id: number;
  github_id: number;
  created: boolean;
}

/// POST /admin/notices
export interface NoticeCreated {
  id: string;
}

export interface NewNotice {
  account_id?: number;
  text: string;
  url?: string;
  expires_at?: number;
}

/// A row of GET /admin/artifacts/reports: `list` in cloud/src/artifact_reports.ts.
export interface ArtifactReport {
  id: number;
  share_id: string;
  /// misleading, harmful, private, copied or other.
  reason: string;
  /// What the person who reported it added.
  note: string | null;
  created_at: number;
  closed_at: number | null;
  closed_by: string | null;
  /// The shared artifact: its public link, its title and whose it is.
  url: string;
  title: string;
  account_id: number;
  login: string;
}

export interface ArtifactReports {
  /// The newest 200, open ones first.
  reports: ArtifactReport[];
  /// Every open report, also those past the list.
  open: number;
}

/// A row of GET /admin/widgets/reports: `listReports` in cloud/src/widgets.ts.
export interface WidgetReport {
  id: number;
  /// "<author>/<name>".
  widget_id: string;
  version: string;
  /// misleading, harmful, broken, copied or other.
  reason: string;
  created_at: number;
  closed_at: number | null;
  closed_by: string | null;
  /// Why the reported version, and the whole widget, are pulled; null while listed.
  version_pulled: string | null;
  widget_pulled: string | null;
}

export interface WidgetReports {
  /// The newest 200, open ones first.
  reports: WidgetReport[];
  /// Every open report, also those past the list.
  open: number;
}
