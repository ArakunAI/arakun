// Cloud environments, on the account host: `arakun-server` in a container
// Arakun runs, which keeps working with the computer off. They run on CPU we
// pay for, so an account asks for access first (GET and POST /cloud/access)
// and the operator grants the `cloud` flag by hand. With it, the account makes
// as many as its plan gives, 3 on the free plan (/cloud/machines), and they
// share one monthly allowance of awake hours (GET /cloud/usage). Each has a
// name of its own, by which the list tells them apart. Once one runs, it is in
// the Computers list like any server, and opening it there wakes it.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import { agoText } from "./format";

/** The account flag the operator grants. cloud/src/cloud_access.ts has the same. */
export const CLOUD_FLAG = "cloud";

export interface Access {
  status: "none" | "pending" | "granted" | "declined";
  requested_at: number | null;
  decided_at: number | null;
  /** For "declined": when the account may ask again, in Unix seconds. */
  retry_at: number | null;
  /** A GitHub account is linked, which asking and starting need. Left out by a service from before the rule. */
  github?: boolean;
  /** The version of the terms that asking agrees to, sent back with the request. Left out by a service without terms. */
  terms?: string;
}

/** The terms for cloud environments, and what is kept about them. The request links to both. */
export const CLOUD_TERMS_URL = "https://github.com/ArakunAI/arakun/blob/main/docs/cloud-terms.md";
export const CLOUD_PRIVACY_URL = "https://github.com/ArakunAI/arakun/blob/main/docs/privacy.md#cloud-environments";

/** The service's `error` when the account has no GitHub account linked. */
export const GITHUB_REQUIRED = "github required";

/** Why an account without GitHub can't ask or start one, and where it links one. */
export const GITHUB_TEXT =
  "Cloud environments need a GitHub account linked to your Arakun account. We look at its age and activity when we decide a request. Link one in Arakun on your computer, in Settings › Account.";

/** Why an environment sleeps and does not wake by itself. */
export type Limit = "stopped_all" | "held" | "allowance_used" | "task_cap";

/** Whether an environment has the secrets the owner's keychain gives it. `update`: its server is too old to keep one from an agent. */
export type Lock = "locked" | "unlocked" | "update";

/** What an environment has from the keychain. The service never answers a value. */
export interface CloudKeychain {
  state: Lock;
  secrets: { name: string; variable: string; hosts: string[] }[];
  /** Unix seconds they were given. */
  at: number | null;
}

/** The answer to giving an environment its secrets. */
export interface CloudGiven extends CloudKeychain {
  /** By variable, what an agent there has in place of each secret. */
  placeholders: Record<string, string>;
}

export interface CloudMachine {
  label: string;
  name: string;
  running: boolean;
  snapshot: boolean;
  /** It slept past the 30 days its disk is kept, so its next start is clean. Left out by a service from before. */
  disk_gone?: boolean;
  last_active: number | null;
  task_ms: number;
  stopped: Limit | null;
  /** How long one task may run, in minutes, or null for no limit. Left out by a service from before the run limit. */
  run_limit_minutes?: number | null;
  /** True while that is the plan's default because the owner has not chosen. */
  run_limit_default?: boolean;
  /** The size its next start uses. Left out by a service from before sizes. */
  size?: string;
  /** The size it runs at, or null while it sleeps. */
  running_size?: string | null;
  /** The server is being installed on a new disk. */
  installing?: boolean;
  /** Left out by a service from before keychains. */
  keychain?: Lock;
}

export interface Usage {
  month: string;
  used_ms: number;
  allowance_ms: number;
  left_ms: number;
  task_cap_ms: number;
  /** How many environments the plan gives. Left out by a service from before the count, which allowed one. */
  max_machines?: number;
  stopped: Exclude<Limit, "task_cap"> | null;
  message: string | null;
}

/** The files of an environment as they were at one time, to go back to or to make another from. */
export interface Checkpoint {
  id: string;
  /** Null for the files from before the last restore: one at most, and the next restore replaces it. */
  name: string | null;
  /** Unix milliseconds of the files. */
  at: number;
  /** Bytes stored. */
  size: number;
}

export interface Checkpoints {
  checkpoints: Checkpoint[];
  /** How many with a name the plan allows. */
  max: number;
}

/** The hosts an environment may reach besides the ones that always work, or null for any. */
export interface Hosts {
  hosts: string[] | null;
}

/** The longest name the service takes for a checkpoint. */
export const MAX_CHECKPOINT_NAME = 100;

/** How many checkpoints count against the plan: the ones with a name. */
export function kept(list: Checkpoints): number {
  return list.checkpoints.filter((c) => c.name !== null).length;
}

export function checkpointName(c: Checkpoint): string {
  return c.name ?? "Before the last restore";
}

/** Under a checkpoint's name: its age and its size. */
export function checkpointLine(c: Checkpoint, now = Date.now() / 1000): string {
  const when = agoText(c.at / 1000, now);
  if (c.name === null) return `${when} · kept until the next one`;
  return `${when} · ${Math.max(1, Math.round(c.size / 1_000_000))} MB`;
}

/** What Restore asks: the question, then what happens to `m` and what does not come back. */
export function restoreQuestion(c: Checkpoint, m: CloudMachine): [string, string] {
  const title = c.name === null ? "Go back to before the last restore?" : `Restore ${c.name}?`;
  const then = m.running ? `${m.name} goes to sleep and starts again with these files.` : `${m.name} has these files when it wakes.`;
  return [
    title,
    `${then} The files it has now are kept, so you can go back.\n\nInstalled packages go, Arakun's list of sessions there starts empty, and you sign in to your plan again.`,
  ];
}

/** What the Network row says is allowed. */
export function hostsLine(h: Hosts): string {
  if (h.hosts === null) return "Any website";
  return h.hosts.length === 1 ? "Only 1 host" : `Only ${h.hosts.length} hosts`;
}

/** The port typed for a preview. Ports under 1024 and the server's own, 7474, are refused by the service. */
export function previewPort(text: string): number | null {
  const t = text.trim();
  if (!/^\d{4,5}$/.test(t)) return null;
  const port = Number(t);
  return port >= 1024 && port <= 65_535 && port !== 7474 ? port : null;
}

/** How many environments the plan gives: one from a service from before the count. */
function maxMachines(u: Usage | null): number {
  return u?.max_machines ?? 1;
}

/** Whether the account may make another environment: fewer than its plan gives. */
export function canMake(machines: readonly CloudMachine[], u: Usage | null): boolean {
  return machines.length < maxMachines(u);
}

/** Under "New cloud environment": what one is, then how many of the plan's count there are. */
export function makeLine(machines: readonly CloudMachine[], u: Usage | null): string {
  if (machines.length === 0) return "Runs Arakun in the cloud, so sessions keep working with your computer off.";
  return `${machines.length} of ${maxMachines(u)} made. They share this month's hours.`;
}

/** The sizes the owner may choose, with what each has. `rate` is how many of the month's hours an hour awake uses. cloud/src/cloud_size.ts has the same. */
export const SIZES = [
  { size: "standard", name: "Standard", cpus: 1, memory: 6, rate: 1 },
  { size: "large", name: "Large", cpus: 2, memory: 12, rate: 2 },
  { size: "xlarge", name: "Extra large", cpus: 4, memory: 24, rate: 4 },
] as const;

/** What a size is called; one that a newer service has, by the service's own word. */
export function sizeName(size: string): string {
  return SIZES.find((s) => s.size === size)?.name ?? size;
}

/** What a size has, and how fast it uses the month's hours when that is faster than the standard one. */
export function sizeLine({ cpus, memory, rate }: (typeof SIZES)[number]): string {
  return `${cpus} vCPU, ${memory} GiB of memory${rate === 1 ? "" : `. Uses your hours ${rate} times as fast.`}`;
}

/** While it runs at another size than the one chosen: when the choice starts to count. */
export function sizeLater(m: CloudMachine): string | null {
  if (!m.size || !m.running_size || m.size === m.running_size) return null;
  return `Runs as ${sizeName(m.running_size)} until it sleeps. The next wake uses ${sizeName(m.size)}.`;
}

/** The run limits the owner may choose, in minutes; null is no limit. cloud/src/cloud_meter.ts has the same. */
export const RUN_LIMITS: readonly (number | null)[] = [60, 120, 240, 480, null];

/** What a run limit's choice says: whole hours as hours, the rest in minutes. */
export function limitLabel(minutes: number | null): string {
  if (minutes === null) return "No limit";
  return minutes % 60 === 0 ? `${minutes / 60} h` : `${minutes} min`;
}

/** Why no limit is a risk, shown while it is chosen. */
export const NO_LIMIT_TEXT = "An agent that gets stuck can use all of this month's hours.";

/** The longest reason the service takes. */
export const MAX_REASON = 500;

/** A length of time as the service says it: whole minutes under an hour, else hours to a tenth. */
export function hours(ms: number): string {
  if (ms < 3_600_000) {
    const m = Math.round(ms / 60_000);
    return m === 1 ? "1 minute" : `${m} minutes`;
  }
  const h = Math.round((ms / 3_600_000) * 10) / 10;
  return h === 1 ? "1 hour" : `${h} hours`;
}

/** What is left of this month's hours. */
export function usageLine(u: Usage): string {
  return `${hours(u.left_ms)} of ${hours(u.allowance_ms)} left this month`;
}

/** Whether the account may ask now: never did, or was declined long enough ago. */
export function canAsk(a: Access, now = Date.now() / 1000): boolean {
  if (a.status === "none") return true;
  return a.status === "declined" && (a.retry_at == null || a.retry_at <= now);
}

/** Where the account's request stands. */
export function accessLine(a: Access, now = Date.now() / 1000): string {
  switch (a.status) {
    case "pending":
      return "You asked for access. We look at each request by hand and send a notice when it is decided.";
    case "granted":
      return "You have access.";
    case "declined":
      if (a.retry_at && a.retry_at > now) {
        const days = Math.ceil((a.retry_at - now) / 86_400);
        return `Not this time. You can ask again in ${days === 1 ? "1 day" : `${days} days`}.`;
      }
      return "Not last time, but you can ask again.";
    default:
      return "A cloud environment keeps your sessions working with your computer off. We give access by hand.";
  }
}

/** Whether it is making its first start: not running, not stopped, and with no disk to wake from or lost. */
export function isStarting(m: CloudMachine): boolean {
  return !m.running && !m.stopped && !m.snapshot && !m.disk_gone;
}

/** What an environment's row says: awake, asleep, or why it stopped. */
export function machineLine(m: CloudMachine, u: Usage | null): string {
  if (m.running) return "Awake";
  switch (m.stopped) {
    case null:
      return isStarting(m) ? "Starting. The first start takes a few minutes." : "Asleep. Starting a session there wakes it.";
    case "task_cap": {
      // The machine's own limit; the plan's in /cloud/usage only from a service that has none.
      const ms = m.run_limit_minutes === undefined ? u?.task_cap_ms : m.run_limit_minutes === null ? undefined : m.run_limit_minutes * 60_000;
      // No limit now, but it stopped at the one it had then.
      if (ms === undefined) return "Stopped at its run limit. Wake it to go on.";
      return `Stopped after ${hours(ms)}, the most one task may run. Wake it to go on.`;
    }
    case "allowance_used":
    case "stopped_all":
    case "held":
      if (u?.message) return u.message;
      return m.stopped === "allowance_used" ? "Stopped: this month's hours are used." : "Stopped by Arakun for now.";
  }
}

/** Under a sleeping environment's state: how long its disk is kept, or that it was removed. Cloudflare keeps a sleeping disk 30 days from the last sleep or wake. */
export function diskLine(m: CloudMachine): string | null {
  if (m.running) return null;
  if (m.snapshot) return "Its disk is kept for 30 days while it sleeps. Each wake starts the 30 days again.";
  if (m.disk_gone) return "It slept for 30 days, so its disk was removed. The next wake starts clean.";
  return null;
}

/** What Remove asks before it deletes an environment. */
export function cloudRemoveQuestion(name: string): string {
  return `Remove ${name}? Its files and sessions go with it.`;
}

/** The service's reason when it gives one. */
async function why(res: Response, fallback: string): Promise<string> {
  try {
    const body = (await res.json()) as { error?: string };
    if (body.error === GITHUB_REQUIRED) return GITHUB_TEXT;
    if (body.error) return body.error;
  } catch {
    // No body to read.
  }
  return fallback;
}

async function get<T>(path: string): Promise<T | null> {
  const res = await fetch(path, { cache: "no-store", credentials: "same-origin" });
  // Signed out, or no access: nothing to show here.
  if (res.status === 401 || res.status === 403) return null;
  // Cloud environments are not set up on this host.
  if (res.status === 503) return null;
  if (!res.ok) throw new Error(String(res.status));
  return (await res.json()) as T;
}

async function send(path: string, method: string, fallback: string, body?: unknown): Promise<Response> {
  const res = await fetch(path, {
    method,
    cache: "no-store",
    credentials: "same-origin",
    headers: body === undefined ? undefined : { "Content-Type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (!res.ok) throw new Error(await why(res, fallback));
  return res;
}

/** Where the account stands with access. Only on the account host. */
export function useCloudAccess(enabled: boolean) {
  return useQuery({ queryKey: ["cloud", "access"], queryFn: () => get<Access>("/cloud/access"), enabled, staleTime: 60_000, retry: false });
}

/** The account's environments; null when the host has none set up. */
export function useCloudMachines(enabled: boolean) {
  return useQuery({
    queryKey: ["cloud", "machines"],
    queryFn: () => get<CloudMachine[]>("/cloud/machines"),
    enabled,
    retry: false,
    // A new environment starts in the background: ask until it runs.
    refetchInterval: (q) => (q.state.data?.some(isStarting) ? 5_000 : 30_000),
  });
}

/** This month's hours. */
export function useCloudUsage(enabled: boolean) {
  return useQuery({ queryKey: ["cloud", "usage"], queryFn: () => get<Usage>("/cloud/usage"), enabled, retry: false, refetchInterval: 60_000 });
}

/** Asks for access, with an optional reason for the reviewer, agreeing to the version of the terms the service named. */
export function useAskAccess() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: async ({ reason, terms }: { reason: string; terms?: string }): Promise<Access> => {
      const body = { ...(reason ? { reason } : {}), ...(terms ? { terms } : {}) };
      const res = await send("/cloud/access", "POST", "Could not ask. Try again.", body);
      return (await res.json()) as Access;
    },
    onSuccess: (a) => qc.setQueryData(["cloud", "access"], a),
    // A refusal can mean the terms changed: ask again, so the next try sends the version in force.
    onError: () => void qc.invalidateQueries({ queryKey: ["cloud", "access"] }),
  });
}

/** Makes another environment and starts it; the service names it and refuses one past the plan's count. */
export function useMakeMachine() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: async (): Promise<CloudMachine> => {
      const res = await send("/cloud/machines", "POST", "Could not make the cloud environment. Try again.", {});
      return (await res.json()) as CloudMachine;
    },
    onSuccess: (m) => {
      qc.setQueryData<CloudMachine[] | null>(["cloud", "machines"], (list) => [...(list ?? []), m]);
      void qc.invalidateQueries({ queryKey: ["machines"] });
    },
    // Refused: another device may have made one meanwhile, so ask for the list again.
    onError: () => void qc.invalidateQueries({ queryKey: ["cloud", "machines"] }),
  });
}

/** Sets how long one task may run on one environment, and keeps the state the service answers with. */
export function useSetRunLimit() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: async ({ m, minutes }: { m: CloudMachine; minutes: number | null }): Promise<CloudMachine> => {
      const path = `/cloud/machines/${encodeURIComponent(m.label)}/run-limit`;
      const res = await send(path, "PUT", "Could not change it. Try again.", { minutes });
      return (await res.json()) as CloudMachine;
    },
    onSuccess: (m) => qc.setQueryData<CloudMachine[] | null>(["cloud", "machines"], (list) => list?.map((x) => (x.label === m.label ? m : x)) ?? list),
  });
}

/** Wakes, stops or removes one environment. */
export function useMachineAction() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: async ({ m, action }: { m: CloudMachine; action: "wake" | "sleep" | "remove" }): Promise<void> => {
      const path = `/cloud/machines/${encodeURIComponent(m.label)}`;
      if (action === "remove") await send(path, "DELETE", "Could not remove it. Try again.");
      else await send(`${path}/${action}`, "POST", action === "wake" ? "Could not wake it. Try again." : "Could not stop it. Try again.");
    },
    onSettled: (_d, _e, { action }) => {
      void qc.invalidateQueries({ queryKey: ["cloud"] });
      if (action === "remove") void qc.invalidateQueries({ queryKey: ["machines"] });
    },
  });
}

/**
 * What asking a sleeping environment to wake came to: `up` once it runs;
 * `none` when there is nothing here to wake, such as a computer of the
 * person's own; `refused` with the sentence to show when the service will not
 * wake it, such as the month's allowance used, or is busy and asks to be tried
 * again; `signedOut` when the session is over; `failed` when no answer came.
 */
export type Knock = { up: true } | { none: true } | { refused: string } | { signedOut: true } | { failed: true };

export const WAKE_FAILED = "Could not wake it. Try again.";

/** How long the page waits for the wake, which answers once the environment runs. */
export const KNOCK_MS = 60_000;

/** POST /cloud/machines/<label>/wake's answer, from its status and body. */
export function knockAnswer(status: number, body: unknown): Knock {
  if (status >= 200 && status <= 299) return { up: true };
  const said = body && typeof body === "object" ? (body as { error?: unknown; limit?: unknown }) : {};
  const sentence = typeof said.error === "string" && said.error ? said.error : WAKE_FAILED;
  // A limit, or starting too often: said only of the account's own cloud environment.
  if (status === 403 && typeof said.limit === "string") return { refused: sentence };
  if (status === 403 && said.error === GITHUB_REQUIRED) return { refused: GITHUB_TEXT };
  if (status === 429) return { refused: sentence };
  // The service could not count the account's starts: a refusal to try again,
  // not a computer with nothing to wake.
  if (status === 503) return { refused: sentence };
  if (status === 401) return { signedOut: true };
  // 404 or another 403: no cloud environment of this account, or none
  // here, so nothing to wake. An account without cloud access hears 403 for
  // any label, a computer of its own too.
  if (status === 404 || status === 403) return { none: true };
  return { failed: true };
}

/** Asks the account host that served this page to wake `label`; the session cookie rides along. */
export async function knockHere(label: string): Promise<Knock> {
  if (!/^[a-z2-7]{16}$/.test(label)) return { none: true };
  // The deadline covers the body too: a wake answers once the environment runs.
  const abort = new AbortController();
  const timer = setTimeout(() => abort.abort(), KNOCK_MS);
  try {
    const res = await fetch(`/cloud/machines/${label}/wake`, { method: "POST", cache: "no-store", credentials: "same-origin", signal: abort.signal });
    let body: unknown = null;
    try {
      body = await res.json();
    } catch (e) {
      if (abort.signal.aborted) throw e;
      // No body, or not JSON.
    }
    return knockAnswer(res.status, body);
  } catch {
    return { failed: true };
  } finally {
    clearTimeout(timer);
  }
}
