// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Every read and change of the panel. A change invalidates the reads it
// touches, always the log, and never edits the cache by hand: the server's
// answer after the change is the truth.

import { queryOptions, useMutation, useQueries, useQueryClient, type QueryClient, type QueryKey } from "@tanstack/react-query";
import { api } from "./api";
import { toast } from "./components/Toasts";
import type {
  AlertKind,
  Alerts,
  ArtifactReports,
  BetaPlatform,
  BetaSignup,
  BetaStores,
  ClosedAnswer,
  CloudMachineRow,
  CloudStop,
  AccessKind,
  AccessRequest,
  FlagsAnswer,
  GitHubAccount,
  LogPage,
  MachineRow,
  Me,
  NewNotice,
  NoticeCreated,
  NoticeRow,
  Plans,
  StoppedAnswer,
  UserDetail,
  UserPage,
  WidgetReports,
} from "./types";

export type RequestStatus = AccessRequest["status"];

/// A query string from the values that are set, with its "?".
function search(params: Record<string, string | number | undefined>): string {
  const query = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) if (value !== undefined) query.set(key, String(value));
  const text = query.toString();
  return text ? `?${text}` : "";
}

export const meQuery = queryOptions({
  queryKey: ["me"],
  queryFn: () => api<Me>("GET", "me"),
});

export const requestsQuery = (kind: AccessKind, status?: RequestStatus) =>
  queryOptions({
    queryKey: ["requests", kind, status ?? "all"],
    queryFn: () => api<AccessRequest[]>("GET", `${kind}/requests${search({ status })}`),
  });

export type SignupStatus = BetaSignup["status"];

export const signupsQuery = ({ status, platform }: { status: SignupStatus; platform?: BetaPlatform }) =>
  queryOptions({
    queryKey: ["signups", { status, platform }],
    queryFn: () => api<BetaSignup[]>("GET", `beta/signups${search({ platform, status })}`),
  });

export const betaStoresQuery = queryOptions({
  queryKey: ["beta-stores"],
  queryFn: () => api<BetaStores>("GET", "beta/stores"),
});

export const usersQuery = ({ q, after }: { q?: string; after?: string }) =>
  queryOptions({
    queryKey: ["users", { q, after }],
    queryFn: () => api<UserPage>("GET", `users${search({ q, after })}`),
  });

export const userQuery = (accountId: number) =>
  queryOptions({
    queryKey: ["user", accountId],
    queryFn: () => api<UserDetail>("GET", `users/${accountId}`),
  });

export const machinesQuery = queryOptions({
  queryKey: ["machines"],
  queryFn: () => api<MachineRow[]>("GET", "machines"),
});

export const cloudMachinesQuery = queryOptions({
  queryKey: ["cloud-machines"],
  queryFn: () => api<CloudMachineRow[]>("GET", "cloud/machines"),
});

export const cloudStopQuery = queryOptions({
  queryKey: ["cloud-stop"],
  queryFn: () => api<CloudStop>("GET", "cloud/stop"),
});

export const artifactReportsQuery = queryOptions({
  queryKey: ["artifact-reports"],
  queryFn: () => api<ArtifactReports>("GET", "artifacts/reports"),
});

export const widgetReportsQuery = queryOptions({
  queryKey: ["widget-reports"],
  queryFn: () => api<WidgetReports>("GET", "widgets/reports"),
});

export const noticesQuery = queryOptions({
  queryKey: ["notices"],
  queryFn: () => api<NoticeRow[]>("GET", "notices"),
});

export const alertsQuery = queryOptions({
  queryKey: ["alerts"],
  queryFn: () => api<Alerts>("GET", "alerts"),
});

export const plansQuery = queryOptions({
  queryKey: ["plans"],
  queryFn: () => api<Plans>("GET", "plans"),
});

export const logQuery = ({ accountId, before }: { accountId?: number; before?: number }) =>
  queryOptions({
    queryKey: ["log", { accountId, before }],
    queryFn: () => api<LogPage>("GET", `log${search({ account_id: accountId, before })}`),
  });

/// The most rows a pending list answers with (`MAX_LIST` in the cloud
/// Worker's access_requests.ts and beta.ts). A count that reaches it means
/// "at least this many".
export const LIST_CAP = 500;

/// What waits for a decision, by screen: the counts in the sidebar and on
/// the Overview. They read the same lists as the screens, so a grant or a
/// decline moves the count with the list. Null while a list loads or when its
/// last read failed: the screen itself says why.
export interface Pending {
  cloud: number | null;
  teams: number | null;
  artifacts: number | null;
  beta: number | null;
  /// Widget reports nobody has decided.
  widgets: number | null;
  /// Reports about shared artifacts nobody has decided.
  artifactReports: number | null;
}

/// The count of a list. Query keeps the last answer when a refresh fails, and
/// a count from before the failure would look current, so a failed read has none.
function countOf(query: { isError: boolean; data: unknown[] | undefined }): number | null {
  return query.isError ? null : (query.data?.length ?? null);
}

/// The open reports, counted by the Worker past the 200 it lists.
function openOf(query: { isError: boolean; data: { open: number } | undefined }): number | null {
  return query.isError ? null : (query.data?.open ?? null);
}

/// A count as the panel shows it: "500+" for a list that was cut off.
export function countText(n: number): string {
  return n >= LIST_CAP ? `${LIST_CAP}+` : String(n);
}

export function usePending(): Pending {
  const [cloud, teams, artifacts, beta, widgets, artifactReports] = useQueries({
    queries: [
      requestsQuery("cloud", "pending"),
      requestsQuery("teams", "pending"),
      requestsQuery("artifacts", "pending"),
      signupsQuery({ status: "pending" }),
      widgetReportsQuery,
      artifactReportsQuery,
    ],
  });
  return {
    cloud: countOf(cloud),
    teams: countOf(teams),
    artifacts: countOf(artifacts),
    beta: countOf(beta),
    widgets: openOf(widgets),
    artifactReports: openOf(artifactReports),
  };
}

// The prefixes that invalidate every page or filter of a list.
const REQUESTS: QueryKey = ["requests"];
const SIGNUPS: QueryKey = ["signups"];
const USERS: QueryKey = ["users"];
const ANY_USER: QueryKey = ["user"];
const NOTICES: QueryKey = ["notices"];
const CLOUD_MACHINES: QueryKey = ["cloud-machines"];
const CLOUD_STOP: QueryKey = ["cloud-stop"];
const ARTIFACT_REPORTS: QueryKey = ["artifact-reports"];
const WIDGET_REPORTS: QueryKey = ["widget-reports"];
const LOG: QueryKey = ["log"];

/// Awaited, so the button stays busy until the lists show the change.
function invalidate(client: QueryClient, keys: QueryKey[]): Promise<unknown> {
  return Promise.all([...keys, LOG].map((queryKey) => client.invalidateQueries({ queryKey })));
}

/// A change to one account: the lists it shows in and its own screen. `done`
/// is what the toast says once the lists show it; a change that reports
/// itself next to its button gives none.
function useAccountChange<V, T>(
  mutationFn: (variables: V) => Promise<T>,
  accountId: (variables: V) => number,
  lists: QueryKey[],
  done?: (variables: V) => string,
) {
  const client = useQueryClient();
  return useMutation({
    mutationFn,
    onSuccess: async (_data, variables) => {
      await invalidate(client, [...lists, userQuery(accountId(variables)).queryKey]);
      if (done) toast(done(variables));
    },
  });
}

/// What each kind of access is called in a sentence.
const ACCESS: Record<AccessKind, string> = { cloud: "cloud access", teams: "Teams access", artifacts: "artifact sharing" };

/// Grants a request and the kind's flag with it.
export function useGrant(kind: AccessKind) {
  return useAccountChange(
    (accountId: number) => api<AccessRequest>("PUT", `${kind}/requests/${accountId}/grant`),
    (accountId) => accountId,
    [REQUESTS, USERS],
    () => `Granted ${ACCESS[kind]}`,
  );
}

export function useDecline(kind: AccessKind) {
  return useAccountChange(
    (accountId: number) => api<AccessRequest>("PUT", `${kind}/requests/${accountId}/decline`),
    (accountId) => accountId,
    [REQUESTS],
    () => `Declined ${ACCESS[kind]}`,
  );
}

type SignupDecision = { accountId: number; platform: BetaPlatform; decision: "admit" | "decline" };

/// Admits or declines a beta sign-up. With the store connected, the Worker
/// changes its testers too; without it, the operator does that first.
export function useDecideSignup() {
  return useAccountChange(
    ({ accountId, platform, decision }: SignupDecision) => api<BetaSignup>("PUT", `beta/signups/${accountId}/${platform}/${decision}`),
    (v) => v.accountId,
    [SIGNUPS],
    (v) => (v.decision === "admit" ? "Admitted to the beta" : "Declined for the beta"),
  );
}

/// Has the store send an admitted tester's invite again.
export function useInviteAgain() {
  return useAccountChange(
    ({ accountId, platform }: Omit<SignupDecision, "decision">) => api<BetaSignup>("POST", `beta/signups/${accountId}/${platform}/invite`),
    (v) => v.accountId,
    [SIGNUPS],
    () => "Sent the invite again",
  );
}

type FlagChange = { accountId: number; flag: string };

export function useAddFlag() {
  return useAccountChange(
    ({ accountId, flag }: FlagChange) => api<FlagsAnswer>("PUT", `users/${accountId}/flags/${encodeURIComponent(flag)}`),
    (v) => v.accountId,
    // A request shows whether the account has the `cloud` flag.
    [USERS, REQUESTS],
    (v) => `Granted the flag ${v.flag}`,
  );
}

export function useRemoveFlag() {
  return useAccountChange(
    ({ accountId, flag }: FlagChange) => api<FlagsAnswer>("DELETE", `users/${accountId}/flags/${encodeURIComponent(flag)}`),
    (v) => v.accountId,
    [USERS, REQUESTS],
    (v) => `Took away the flag ${v.flag}`,
  );
}

export function useSetPlan() {
  return useAccountChange(
    ({ accountId, plan }: { accountId: number; plan: string }) => api<void>("PUT", `users/${accountId}/plan`, { plan }),
    (v) => v.accountId,
    [USERS],
    (v) => `Set the plan to ${v.plan}`,
  );
}

export function useBlock() {
  return useAccountChange(
    ({ accountId, reason }: { accountId: number; reason?: string }) => api<void>("PUT", `users/${accountId}/block`, { reason }),
    (v) => v.accountId,
    // A request and a sign-up show whether the account is blocked.
    [USERS, REQUESTS, SIGNUPS],
    () => "Blocked the account",
  );
}

export function useUnblock() {
  return useAccountChange(
    (accountId: number) => api<void>("DELETE", `users/${accountId}/block`),
    (accountId) => accountId,
    [USERS, REQUESTS, SIGNUPS],
    () => "Unblocked the account",
  );
}

/// Ends every signed-in device of the account.
export function useCloseSessions() {
  return useAccountChange(
    (accountId: number) => api<ClosedAnswer>("DELETE", `users/${accountId}/sessions`),
    (accountId) => accountId,
    [],
  );
}

/// Puts one cloud machine to sleep now. It may wake again at its owner's
/// next knock: a hold keeps an account's machines down.
export function useSleepMachine() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ label }: { label: string; accountId: number }) => api<void>("POST", `cloud/machines/${encodeURIComponent(label)}/sleep`),
    onSuccess: async (_data, v) => {
      await invalidate(client, [CLOUD_MACHINES, userQuery(v.accountId).queryKey]);
      toast("Put the cloud environment to sleep");
    },
  });
}

/// Stops every cloud machine and keeps them down until useResumeAll.
export function useStopAll() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (reason?: string) => api<StoppedAnswer>("PUT", "cloud/stop", { reason }),
    onSuccess: async () => {
      await invalidate(client, [CLOUD_MACHINES, CLOUD_STOP]);
      toast("Stopped every cloud environment");
    },
  });
}

export function useResumeAll() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: () => api<void>("DELETE", "cloud/stop"),
    onSuccess: async () => {
      await invalidate(client, [CLOUD_MACHINES, CLOUD_STOP]);
      toast("Cloud environments may run again");
    },
  });
}

/// Stops one account's cloud machines and keeps them down; its flag stays.
export function useHold() {
  return useAccountChange(
    ({ accountId, reason }: { accountId: number; reason?: string }) => api<StoppedAnswer>("PUT", `users/${accountId}/cloud/stop`, { reason }),
    (v) => v.accountId,
    [CLOUD_MACHINES],
    () => "Stopped the account's cloud environments",
  );
}

export function useRelease() {
  return useAccountChange(
    (accountId: number) => api<void>("DELETE", `users/${accountId}/cloud/stop`),
    (accountId) => accountId,
    [CLOUD_MACHINES],
    () => "The account's cloud environments may run again",
  );
}

/// Takes a shared artifact down: its link stops working.
export function useRemoveShare() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => api<void>("DELETE", `artifacts/shares/${encodeURIComponent(id)}`),
    onSuccess: async () => {
      await invalidate(client, [ARTIFACT_REPORTS]);
      toast("Removed the shared artifact");
    },
  });
}

/// Marks every open report of a shared artifact decided. The artifact stays.
export function useCloseArtifactReports() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => api<void>("PUT", `artifacts/shares/${encodeURIComponent(id)}/reports/close`),
    onSuccess: async () => {
      await invalidate(client, [ARTIFACT_REPORTS]);
      toast("Marked the reports decided");
    },
  });
}

/// The path of a widget, or of one version of it. The ID is "<author>/<name>".
function widgetPath(id: string, version: string | null): string {
  const path = id.split("/").map(encodeURIComponent).join("/");
  return version === null ? path : `${path}/${encodeURIComponent(version)}`;
}

type WidgetTarget = { id: string; version: string | null };

/// Pulls a widget, or one version of it, from the list, with the reason people read.
export function usePullWidget() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ id, version, reason }: WidgetTarget & { reason: string }) => api<void>("PUT", `widgets/${widgetPath(id, version)}/pull`, { reason }),
    onSuccess: async (_data, v) => {
      await invalidate(client, [WIDGET_REPORTS]);
      toast(v.version === null ? `Pulled the widget ${v.id}` : `Pulled ${v.id} ${v.version}`);
    },
  });
}

export function useUnpullWidget() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ id, version }: WidgetTarget) => api<void>("DELETE", `widgets/${widgetPath(id, version)}/pull`),
    onSuccess: async (_data, v) => {
      await invalidate(client, [WIDGET_REPORTS]);
      toast(v.version === null ? `Listed the widget ${v.id} again` : `Listed ${v.id} ${v.version} again`);
    },
  });
}

/// Marks a report decided, whatever was decided.
export function useCloseReport() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (id: number) => api<void>("PUT", `widgets/reports/${id}/close`),
    onSuccess: async () => {
      await invalidate(client, [WIDGET_REPORTS]);
      toast("Marked the report decided");
    },
  });
}

/// The account of a GitHub user, made if it has none, so the operator can set
/// it up before the person first signs in.
export function useGitHubAccount() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (githubId: number) => api<GitHubAccount>("PUT", `github/${githubId}`),
    onSuccess: () => invalidate(client, [USERS]),
  });
}

export function useCreateNotice() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (notice: NewNotice) => api<NoticeCreated>("POST", "notices", notice),
    onSuccess: (_data, notice) =>
      invalidate(client, notice.account_id === undefined ? [NOTICES] : [NOTICES, userQuery(notice.account_id).queryKey]),
  });
}

export function useDeleteNotice() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => api<void>("DELETE", `notices/${encodeURIComponent(id)}`),
    // The ID does not say whose notice it was, so every account's screen.
    onSuccess: async () => {
      await invalidate(client, [NOTICES, ANY_USER]);
      toast("Took back the notice");
    },
  });
}

/// A change to the Discord alerts. The Worker answers with the state after it,
/// which goes in the cache as it is: KV can give a read right after a write
/// the old value.
function useAlertsChange<V>(mutationFn: (variables: V) => Promise<Alerts>, done?: (alerts: Alerts) => string | null) {
  const client = useQueryClient();
  return useMutation({
    mutationFn,
    onSuccess: async (alerts) => {
      client.setQueryData(alertsQuery.queryKey, alerts);
      await invalidate(client, []);
      const text = done?.(alerts);
      if (text) toast(text);
    },
  });
}

export function useConnectAlerts() {
  return useAlertsChange(
    (to: { url: string } | { channel: string }) => api<Alerts>("PUT", "channel" in to ? "alerts/channel" : "alerts/webhook", to),
    () => "Connected Discord",
  );
}

/// Asks for Discord's page where the operator says which account is theirs,
/// and goes there. Discord comes back to the Alerts page.
export function useStartDiscordLink() {
  return useMutation({
    mutationFn: () => api<{ url: string }>("POST", "alerts/link"),
    onSuccess: ({ url }) => window.location.assign(url),
  });
}

export function useFinishDiscordLink() {
  return useAlertsChange(
    (from: { code: string; state: string }) => api<Alerts>("PUT", "alerts/link", from),
    () => "Linked your Discord account",
  );
}

export function useRemoveDiscordOperator() {
  return useAlertsChange(
    (id: string) => api<Alerts>("DELETE", `alerts/operators/${id}`),
    () => "Removed the Discord account",
  );
}

/// Posts a test. A failed one shows on the page, from the state.
export function useTestAlerts() {
  return useAlertsChange(
    () => api<Alerts>("POST", "alerts/test"),
    (alerts) => (alerts.failed ? null : "Sent a test to Discord"),
  );
}

export function useSetAlertKind() {
  return useAlertsChange(({ kind, on }: { kind: AlertKind; on: boolean }) => api<Alerts>("PUT", "alerts/kinds", { [kind]: on }));
}

export function useDisconnectAlerts() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: () => api<void>("DELETE", "alerts/webhook"),
    onSuccess: async () => {
      client.setQueryData(alertsQuery.queryKey, (old) => old && { ...old, channel: null, webhook: null, failed: null });
      await invalidate(client, []);
      toast("Disconnected Discord");
    },
  });
}
