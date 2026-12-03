// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The watch from outside the Worker (scripts/watch.mjs runs it, and the
// workflows cloud-health.yml, cloud-check.yml and cloud-deploy.yml run that):
// the health probe, what the staff channel reads after a probe or a check,
// the outcome of the run before, and the warning before the check's session
// runs out. Every network call takes a `fetch`, so the tests run it all.
//
// The memory between runs is GitHub's own list of the workflow's runs: the
// newest finished one before this run says whether the last probe or check
// failed. A post goes out on a change only, so a long outage is one post and
// one more when it works again.

export type Outcome = "success" | "failure";

/// The most days a session lives after its sign-in (MAX_SESSION_DAYS in
/// src/auth.ts, which a test compares).
export const SESSION_DAYS_MAX = 180;

const DAY = 86_400;
const REQUEST_MS = 20_000;
/// A probe tries this many times, `retryMs` apart, before it fails.
const TRIES = 3;
/// The longest detail a post carries.
const MAX_DETAIL = 300;

export type Health = { ok: true; stopped: boolean } | { ok: false; why: string };

/// GET <base>/healthz (src/health.ts).
export async function probeHealth(base: string, f: typeof fetch = fetch, retryMs = 15_000): Promise<Health> {
  let why = "";
  for (let i = 0; i < TRIES; i++) {
    if (i > 0) await new Promise((r) => setTimeout(r, retryMs));
    try {
      const res = await f(`${base}/healthz`, { signal: AbortSignal.timeout(REQUEST_MS) });
      // Null for what is not our JSON: a Cloudflare error page, say.
      const body = (await res.json().catch(() => null)) as { ok?: unknown; database?: unknown; cloud_stopped?: unknown } | null;
      if (res.ok && body?.ok === true) return { ok: true, stopped: body.cloud_stopped === true };
      const parts = [body?.database === false ? "the database does not answer" : null, body && body.cloud_stopped === null ? "the stop switch cannot be read" : null].filter((p) => p !== null);
      why = `it answered ${res.status}${parts.length ? `: ${parts.join(", ")}` : ""}`;
    } catch (e) {
      why = `no answer: ${e instanceof Error ? e.message : String(e)}`;
    }
  }
  return { ok: false, why };
}

export type Args = { command: "health" | "check" | "session"; was?: Outcome | "github"; context?: string } | { error: string };

/// The command line of scripts/watch.mjs: a command, then `--was` and
/// `--context`, each with a value.
export function parseArgs(argv: string[]): Args {
  const [command, ...rest] = argv;
  if (!command) return { error: "no command" };
  if (command !== "health" && command !== "check" && command !== "session") return { error: `no such command: ${command}` };
  const out: { command: typeof command; was?: Outcome | "github"; context?: string } = { command };
  for (let i = 0; i < rest.length; i += 2) {
    const [name, value = ""] = [rest[i]!, rest[i + 1]];
    if (name === "--was") {
      if (value !== "success" && value !== "failure" && value !== "github") return { error: `--was is success, failure or github, not ${value}` };
      out.was = value;
    } else if (name === "--context") {
      out.context = value;
    } else {
      return { error: `no such flag: ${name}` };
    }
  }
  return out;
}

/// What a post names for a check that ended with `code`: the failed step and
/// its error, or undefined for a pass.
export function checkDetail(output: string, code: number): string | undefined {
  const failed = checkFailure(output);
  if (failed) return `${failed.step}${failed.error ? `: ${failed.error}` : ""}`;
  return code === 0 ? undefined : `the script ended with ${code} before a step`;
}

/// Why a check should not run now, or null. While the operator stops every
/// machine the wake is refused, which is no news. While a deploy runs, the
/// Worker may change under the check, and the deploy checks after itself.
export function skipReason(health: Health, deploying: boolean): string | null {
  if (health.ok && health.stopped) return "every cloud machine is stopped by the operator, so there is no check";
  if (deploying) return "a deploy is running and checks a cloud machine after itself, so there is no check now";
  return null;
}

/// The exit code of a skipped check: the outcome of the run before, so the
/// run after compares with the last check that ran. A skip after a failure
/// stays red without a post; a pass after it then posts that it works again.
export function skipCode(was: Outcome | undefined): number {
  return was === "failure" ? 1 : 0;
}

/// The workflows a deploy runs in: by hand, cloud-deploy.yml; for a release,
/// release.yml, which calls it as its `Cloud` job.
const DEPLOY_WORKFLOWS = ["cloud-deploy.yml", "release.yml"];
/// The name of the deploy job of cloud-deploy.yml, after `Cloud / ` in a release.
const DEPLOY_JOB = "Deploy the cloud";

/// Whether a deploy job runs or waits to run now, in a run of either
/// workflow in progress; false when GitHub does not say.
export async function deployRunning(env: GitHubEnv, f: typeof fetch = fetch): Promise<boolean> {
  const gh = github(env, f);
  if (!gh) return false;
  for (const workflow of DEPLOY_WORKFLOWS) {
    const runs = (await gh<{ workflow_runs?: { id: number }[] }>(`actions/workflows/${workflow}/runs?status=in_progress&per_page=10`))?.workflow_runs ?? [];
    for (const run of runs) {
      const jobs = (await gh<{ jobs?: { name: string; status: string }[] }>(`actions/runs/${run.id}/jobs?per_page=100`))?.jobs ?? [];
      if (jobs.some((j) => j.name.replace(/^Cloud \/ /, "").startsWith(DEPLOY_JOB) && j.status !== "completed")) return true;
    }
  }
  return false;
}

/// GET of a path under the repository in GitHub's API, as JSON; null for a
/// refusal or no answer. Null itself without what GitHub Actions gives a step.
function github(env: GitHubEnv, f: typeof fetch): (<T>(path: string) => Promise<T | null>) | null {
  const { GITHUB_API_URL: api, GITHUB_REPOSITORY: repo, GITHUB_TOKEN: token } = env;
  if (!api || !repo || !token) return null;
  return async <T>(path: string): Promise<T | null> => {
    try {
      const res = await f(`${api}/repos/${repo}/${path}`, {
        headers: { Authorization: `Bearer ${token}`, Accept: "application/vnd.github+json", "User-Agent": "arakun-cloud-watch" },
        signal: AbortSignal.timeout(REQUEST_MS),
      });
      if (!res.ok) {
        await res.body?.cancel();
        return null;
      }
      return (await res.json()) as T;
    } catch {
      return null;
    }
  };
}

/// The step a failed check names on its last line, with the error its FAIL
/// line gives; null for a check that did not fail (scripts/machine-check.mjs).
export function checkFailure(output: string): { step: string; error: string } | null {
  const lines = output.split("\n");
  const last = [...lines].reverse().find((l) => l.startsWith("the check failed at: "));
  if (!last) return null;
  const step = last.slice("the check failed at: ".length).trim();
  const fail = lines.find((l) => l.startsWith(`FAIL ${step}: `));
  return { step, error: fail ? fail.slice(`FAIL ${step}: `.length).trim() : "" };
}

export interface Report {
  what: "health" | "check";
  /// The Worker's host, which the health post names.
  host: string;
  outcome: Outcome;
  /// The run before's outcome; undefined when unknown or not asked (the
  /// deploy's check, which posts each failure).
  was?: Outcome;
  /// What ran the check, such as "after the deploy of release v1.2.3".
  context?: string;
  /// What failed: the probe's reason, or the check's `step: error`.
  detail?: string;
  /// The run's page.
  run?: string;
}

/// What the staff channel reads, or null when nothing changed: a failure
/// after a pass or an unknown run, and a pass after a failure.
export function message(r: Report): string | null {
  const failed = r.outcome === "failure";
  if (failed ? r.was === "failure" : r.was !== "failure") return null;
  const link = r.run ? ` <${r.run}>` : "";
  const detail = oneLine(r.detail ?? "");
  if (r.what === "health") {
    return failed ? `**Cloud health:** ${r.host}/healthz fails: ${detail}.${link}` : `**Cloud health:** ${r.host}/healthz works again.${link}`;
  }
  const ctx = r.context ? ` (${oneLine(r.context)})` : "";
  if (!failed) return `**Cloud machine check** works again${ctx}.${link}`;
  const hint = / answered 401\b/.test(detail) ? ` The check's session may have run out: see "Watching the cloud" in cloud/README.md.` : "";
  return `**Cloud machine check** failed${ctx} at ${detail || "a step"}.${hint}${link}`;
}

function oneLine(text: string): string {
  const flat = text.replace(/\s+/g, " ").trim().replace(/\.$/, "");
  return flat.length > MAX_DETAIL ? `${flat.slice(0, MAX_DETAIL)}…` : flat;
}

/// The variables GitHub Actions gives a step, with the token the workflow passes.
export interface GitHubEnv {
  GITHUB_API_URL?: string;
  GITHUB_REPOSITORY?: string;
  GITHUB_RUN_ID?: string;
  GITHUB_RUN_ATTEMPT?: string;
  GITHUB_TOKEN?: string;
  GITHUB_WORKFLOW_REF?: string;
}

/// The outcome of the newest finished run of this workflow on main before
/// this one; undefined outside GitHub, without one, or when GitHub does not
/// answer, which counts as a pass. A cancelled run says nothing either way.
export async function previousOutcome(env: GitHubEnv, f: typeof fetch = fetch): Promise<Outcome | undefined> {
  const { GITHUB_RUN_ID: id, GITHUB_WORKFLOW_REF: ref } = env;
  const file = ref?.match(/\/\.github\/workflows\/([^@/]+)@/)?.[1];
  const gh = github(env, f);
  if (!gh || !id || !file) return undefined;
  const finished = (c: string | null | undefined): c is Outcome => c === "success" || c === "failure";
  // A re-run replaces its attempt's outcome in the list, so the run before
  // a re-run is the attempt before it, when one finished.
  for (let attempt = Number(env.GITHUB_RUN_ATTEMPT ?? 1) - 1; attempt >= 1; attempt--) {
    const run = await gh<{ conclusion?: string | null }>(`actions/runs/${id}/attempts/${attempt}`);
    if (!run) break;
    if (finished(run.conclusion)) return run.conclusion;
  }
  const runs = (await gh<{ workflow_runs?: { id: number; conclusion: string | null }[] }>(`actions/workflows/${file}/runs?branch=main&per_page=20`))?.workflow_runs ?? [];
  return runs.find((r) => String(r.id) !== id && finished(r.conclusion))?.conclusion as Outcome | undefined;
}

/// Whole days until the session the token names runs out, counted from its
/// sign-in (GET /sessions); null when the Worker does not say. The daily
/// check uses it, so it never runs out sooner from lack of use.
export async function sessionDaysLeft(base: string, session: string, f: typeof fetch = fetch, now = Math.floor(Date.now() / 1000)): Promise<number | null> {
  try {
    const res = await f(`${base}/sessions`, { headers: { Authorization: `Bearer ${session}` }, signal: AbortSignal.timeout(REQUEST_MS) });
    if (!res.ok) return null;
    const current = ((await res.json()) as { created_at: number; current: boolean }[]).find((s) => s.current);
    if (!current) return null;
    // UTC days, not 24-hour spans, so a run that starts late counts the
    // same as one on time and each day's run counts one less.
    return Math.floor((current.created_at + SESSION_DAYS_MAX * DAY) / DAY) - Math.floor(now / DAY);
  } catch {
    return null;
  }
}

/// The warning before the session runs out: at 30 and 14 days, then each
/// day from 7. Null on other days.
export function renewText(days: number, now = Math.floor(Date.now() / 1000)): string | null {
  if (!(days <= 7 || days === 14 || days === 30)) return null;
  const when = days <= 0 ? "today" : `in ${days} day${days === 1 ? "" : "s"}, on ${new Date((now + days * DAY) * 1000).toISOString().slice(0, 10)}`;
  return `**Cloud machine check:** its session runs out ${when}. Make a new one: "Watching the cloud" in cloud/README.md.`;
}

/// Posts to a Discord webhook. No mention pings anyone and no link unfolds
/// (flag 4, SUPPRESS_EMBEDS). False when Discord did not take it.
export async function post(webhook: string, text: string, f: typeof fetch = fetch): Promise<boolean> {
  try {
    const res = await f(webhook, {
      method: "POST",
      redirect: "manual",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ content: text, allowed_mentions: { parse: [] }, flags: 4 }),
      signal: AbortSignal.timeout(REQUEST_MS),
    });
    await res.body?.cancel();
    return res.ok;
  } catch {
    return false;
  }
}
