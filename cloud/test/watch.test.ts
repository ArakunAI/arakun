// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The scheduled watch's logic (scripts/watch.ts): the health probe, what the
// staff channel reads after a check, the memory of the run before, and the
// warning before the check's session runs out.
import { describe, expect, it } from "vitest";
import { MAX_SESSION_DAYS } from "../src/auth";
import {
  checkDetail,
  checkFailure,
  deployRunning,
  message,
  parseArgs,
  post,
  previousOutcome,
  probeHealth,
  renewText,
  sessionDaysLeft,
  skipCode,
  skipReason,
  SESSION_DAYS_MAX,
} from "../scripts/watch.ts";

const BASE = "https://app.example.test";
const DAY = 86_400;

/// A fetch that answers from a list, one per call, and remembers the requests.
function fakeFetch(answers: (Response | Error)[]) {
  const calls: { url: string; init?: RequestInit }[] = [];
  const f = (async (url: string | URL | Request, init?: RequestInit) => {
    calls.push({ url: String(url), init });
    const next = answers.shift();
    if (!next) throw new Error("no more answers");
    if (next instanceof Error) throw next;
    return next;
  }) as typeof fetch;
  return { f, calls };
}

describe("the health probe", () => {
  it("passes on a 200 that says ok, and says whether cloud machines are stopped", async () => {
    const { f, calls } = fakeFetch([Response.json({ ok: true, database: true, cloud_stopped: true })]);
    expect(await probeHealth(BASE, f, 0)).toEqual({ ok: true, stopped: true });
    expect(calls[0]!.url).toBe(`${BASE}/healthz`);
  });

  it("tries three times before it fails, so one lost request does not alert", async () => {
    const { f, calls } = fakeFetch([new TypeError("fetch failed"), Response.json({ ok: false, database: false, cloud_stopped: false }, { status: 503 }), Response.json({ ok: true, database: true, cloud_stopped: false })]);
    expect(await probeHealth(BASE, f, 0)).toEqual({ ok: true, stopped: false });
    expect(calls).toHaveLength(3);
  });

  it("names what failed the last time", async () => {
    const down = () => Response.json({ ok: false, database: false, cloud_stopped: null }, { status: 503 });
    expect(await probeHealth(BASE, fakeFetch([down(), down(), down()]).f, 0)).toEqual({
      ok: false,
      why: "it answered 503: the database does not answer, the stop switch cannot be read",
    });
    const kv = () => Response.json({ ok: false, database: true, cloud_stopped: null }, { status: 503 });
    expect(await probeHealth(BASE, fakeFetch([kv(), kv(), kv()]).f, 0)).toEqual({ ok: false, why: "it answered 503: the stop switch cannot be read" });
    const gone = new TypeError("fetch failed");
    expect(await probeHealth(BASE, fakeFetch([gone, gone, gone]).f, 0)).toEqual({ ok: false, why: "no answer: fetch failed" });
    const html = () => new Response("<html>Bad gateway</html>", { status: 502 });
    expect(await probeHealth(BASE, fakeFetch([html(), html(), html()]).f, 0)).toEqual({ ok: false, why: "it answered 502" });
  });
});

describe("a failed check's output", () => {
  it("gives the step and its error", () => {
    const out = [
      "checking a cloud machine on https://app.arakun.dev",
      "ok   remove an earlier check's machine  (0 s)",
      "ok   make  (1 s)",
      "FAIL wake: the wake answered 403: Cloud environments are stopped for now.",
      "ok   remove  (1 s)",
      "",
      "the check failed at: wake",
    ].join("\n");
    expect(checkFailure(out)).toEqual({ step: "wake", error: "the wake answered 403: Cloud environments are stopped for now." });
  });

  it("says nothing for a check that passed, and has a step without its error", () => {
    expect(checkFailure("ok   make  (1 s)\n\nthe check passed\n")).toBeNull();
    expect(checkFailure("the check failed at: sleep\n")).toEqual({ step: "sleep", error: "" });
  });
});

describe("what the staff channel reads", () => {
  const run = "https://github.com/o/r/actions/runs/1";

  it("posts a failure after a pass, or with no run before, and not again while it fails", () => {
    const failed = { what: "health" as const, host: "app.arakun.dev", outcome: "failure" as const, detail: "it answered 503: the database does not answer", run };
    expect(message({ ...failed, was: "success" })).toBe(`**Cloud health:** app.arakun.dev/healthz fails: it answered 503: the database does not answer. <${run}>`);
    expect(message({ ...failed, was: undefined })).not.toBeNull();
    expect(message({ ...failed, was: "failure" })).toBeNull();
  });

  it("posts when it works again, and nothing for a pass after a pass", () => {
    expect(message({ what: "health", host: "app.arakun.dev", outcome: "success", was: "failure", run })).toBe(`**Cloud health:** app.arakun.dev/healthz works again. <${run}>`);
    expect(message({ what: "health", host: "app.arakun.dev", outcome: "success", was: "success", run })).toBeNull();
    expect(message({ what: "health", host: "app.arakun.dev", outcome: "success", run })).toBeNull();
  });

  it("names the check's step, what ran it, and a session that may have run out", () => {
    expect(message({ what: "check", host: "app.arakun.dev", outcome: "failure", context: "after the deploy of release v1.2.3", detail: "wake: the wake answered 503: busy", run })).toBe(
      `**Cloud machine check** failed (after the deploy of release v1.2.3) at wake: the wake answered 503: busy. <${run}>`,
    );
    expect(message({ what: "check", host: "app.arakun.dev", outcome: "failure", detail: "remove an earlier check's machine: GET /cloud/machines answered 401: not signed in" })).toContain(
      'The check\'s session may have run out: see "Watching the cloud" in cloud/README.md.',
    );
    expect(message({ what: "check", host: "app.arakun.dev", outcome: "success", was: "failure", context: "daily" })).toBe("**Cloud machine check** works again (daily).");
  });

  it("keeps the detail to one short line", () => {
    const text = message({ what: "check", host: "h", outcome: "failure", detail: `wake: ${"x".repeat(1000)}\nsecond line` })!;
    expect(text).not.toContain("\n");
    expect(text.length).toBeLessThan(400);
  });
});

describe("the run before", () => {
  const ghEnv = {
    GITHUB_API_URL: "https://api.github.test",
    GITHUB_REPOSITORY: "o/r",
    GITHUB_RUN_ID: "300",
    GITHUB_TOKEN: "ghs_token",
    GITHUB_WORKFLOW_REF: "o/r/.github/workflows/cloud-health.yml@refs/heads/main",
  };

  it("is the attempt before on a re-run, which replaces that attempt's outcome", async () => {
    const { f, calls } = fakeFetch([Response.json({ id: 300, run_attempt: 2, conclusion: "cancelled" }), Response.json({ id: 300, run_attempt: 1, conclusion: "failure" })]);
    expect(await previousOutcome({ ...ghEnv, GITHUB_RUN_ATTEMPT: "3" }, f)).toBe("failure");
    expect(calls.map((c) => c.url)).toEqual(["https://api.github.test/repos/o/r/actions/runs/300/attempts/2", "https://api.github.test/repos/o/r/actions/runs/300/attempts/1"]);
  });

  it("falls back to the list of runs when GitHub refuses the attempt before", async () => {
    const { f, calls } = fakeFetch([new Response("no", { status: 500 }), Response.json({ workflow_runs: [{ id: 299, conclusion: "success" }] })]);
    expect(await previousOutcome({ ...ghEnv, GITHUB_RUN_ATTEMPT: "2" }, f)).toBe("success");
    expect(calls[1]!.url).toContain("/actions/workflows/cloud-health.yml/runs");
  });

  it("is the newest finished run of this workflow on main other than this one", async () => {
    const { f, calls } = fakeFetch([
      Response.json({
        workflow_runs: [
          { id: 300, conclusion: null },
          { id: 299, conclusion: "cancelled" },
          { id: 298, conclusion: "failure" },
          { id: 297, conclusion: "success" },
        ],
      }),
    ]);
    expect(await previousOutcome(ghEnv, f)).toBe("failure");
    expect(calls[0]!.url).toBe("https://api.github.test/repos/o/r/actions/workflows/cloud-health.yml/runs?branch=main&per_page=20");
    expect(new Headers(calls[0]!.init?.headers).get("Authorization")).toBe("Bearer ghs_token");
  });

  it("is unknown without one, without GitHub, or when GitHub does not answer", async () => {
    expect(await previousOutcome(ghEnv, fakeFetch([Response.json({ workflow_runs: [{ id: 300, conclusion: null }] })]).f)).toBeUndefined();
    expect(await previousOutcome({}, fakeFetch([]).f)).toBeUndefined();
    expect(await previousOutcome(ghEnv, fakeFetch([new Response("no", { status: 500 })]).f)).toBeUndefined();
    expect(await previousOutcome(ghEnv, fakeFetch([new TypeError("fetch failed")]).f)).toBeUndefined();
  });
});

describe("the check's session", () => {
  const now = 1_800_000_000;

  it("runs out at most 180 days after its sign-in, as auth.ts says", () => {
    expect(SESSION_DAYS_MAX).toBe(MAX_SESSION_DAYS);
  });

  it("counts the UTC days left from the current session's sign-in", async () => {
    // 1_800_000_000 is 08:00 UTC; the session ends at 07:00, ten days on.
    const created = now - 170 * DAY - 3600;
    const { f, calls } = fakeFetch([
      Response.json([
        { id: "a", created_at: now - 10 * DAY, current: false },
        { id: "b", created_at: created, current: true },
      ]),
    ]);
    expect(await sessionDaysLeft(BASE, "tok", f, now)).toBe(10);
    expect(calls[0]!.url).toBe(`${BASE}/sessions`);
    expect(new Headers(calls[0]!.init?.headers).get("Authorization")).toBe("Bearer tok");
  });

  it("counts one day less each day, however late a daily run starts", async () => {
    const created = now - 160 * DAY + 600;
    const list = () => [Response.json([{ id: "b", created_at: created, current: true }])];
    const days: number[] = [];
    // A run on time, one 20 minutes late, then one on time again.
    for (const [d, late] of [[0, 0], [1, 1200], [2, 0]] as const) days.push((await sessionDaysLeft(BASE, "tok", fakeFetch(list()).f, now + d * DAY + late))!);
    expect(days).toEqual([20, 19, 18]);
  });

  it("is unknown when the Worker refuses it", async () => {
    expect(await sessionDaysLeft(BASE, "tok", fakeFetch([Response.json({ error: "not signed in" }, { status: 401 })]).f, now)).toBeNull();
    expect(await sessionDaysLeft(BASE, "tok", fakeFetch([Response.json([{ id: "a", created_at: 1, current: false }])]).f, now)).toBeNull();
  });

  it("warns at 30 and 14 days, then every day from 7", () => {
    const warned = Array.from({ length: 40 }, (_, d) => d).filter((d) => renewText(d, now) !== null);
    expect(warned).toEqual([0, 1, 2, 3, 4, 5, 6, 7, 14, 30]);
    expect(renewText(7, now)).toBe(
      `**Cloud machine check:** its session runs out in 7 days, on ${new Date((now + 7 * DAY) * 1000).toISOString().slice(0, 10)}. Make a new one: "Watching the cloud" in cloud/README.md.`,
    );
    expect(renewText(0, now)).toContain("runs out today");
  });
});

describe("posting", () => {
  it("sends the text with no mentions and no previews, and says whether Discord took it", async () => {
    const { f, calls } = fakeFetch([new Response(null, { status: 204 }), new Response(null, { status: 404 }), new TypeError("fetch failed")]);
    expect(await post("https://discord.test/hook", "hello @everyone", f)).toBe(true);
    expect(JSON.parse(String(calls[0]!.init?.body))).toEqual({ content: "hello @everyone", allowed_mentions: { parse: [] }, flags: 4 });
    expect(await post("https://discord.test/hook", "x", f)).toBe(false);
    expect(await post("https://discord.test/hook", "x", f)).toBe(false);
  });
});

describe("the command line", () => {
  it("takes a command and the two flags, and refuses anything else", () => {
    expect(parseArgs(["check", "--was", "github", "--context", "--was"])).toEqual({ command: "check", was: "github", context: "--was" });
    expect(parseArgs(["health"])).toEqual({ command: "health" });
    expect(parseArgs(["health", "--wass", "x"])).toEqual({ error: "no such flag: --wass" });
    expect(parseArgs(["health", "--was", "maybe"])).toEqual({ error: "--was is success, failure or github, not maybe" });
    expect(parseArgs(["check", "--was"])).toEqual({ error: "--was is success, failure or github, not " });
    expect(parseArgs(["deploy"])).toEqual({ error: "no such command: deploy" });
    expect(parseArgs([])).toEqual({ error: "no command" });
  });

  it("names what failed in a check from its output and exit code", () => {
    expect(checkDetail("FAIL wake: refused\n\nthe check failed at: wake\n", 1)).toBe("wake: refused");
    expect(checkDetail("the check failed at: sleep\n", 1)).toBe("sleep");
    expect(checkDetail("Set ARAKUN_CHECK_BASE ...\n", 2)).toBe("the script ended with 2 before a step");
    expect(checkDetail("the check passed\n", 0)).toBeUndefined();
  });
});

describe("whether to check", () => {
  const ghEnv = { GITHUB_API_URL: "https://api.github.test", GITHUB_REPOSITORY: "o/r", GITHUB_TOKEN: "ghs_token" };

  it("skips while every cloud machine is stopped, and while a deploy runs", () => {
    expect(skipReason({ ok: true, stopped: true }, false)).toContain("stopped by the operator");
    expect(skipReason({ ok: true, stopped: false }, true)).toContain("a deploy is running");
    expect(skipReason({ ok: true, stopped: false }, false)).toBeNull();
    // A health route that fails is no reason to skip: the check says more.
    expect(skipReason({ ok: false, why: "it answered 503" }, false)).toBeNull();
  });

  it("ends a skipped run as the run before ended, so the next run's memory holds", () => {
    expect(skipCode("failure")).toBe(1);
    expect(skipCode("success")).toBe(0);
    expect(skipCode(undefined)).toBe(0);
  });

  const runs = (...ids: number[]) => Response.json({ workflow_runs: ids.map((id) => ({ id })) });
  const jobs = (...list: [string, string][]) => Response.json({ jobs: list.map(([name, status]) => ({ name, status })) });

  it("sees a deploy by hand: a deploy job of cloud-deploy.yml not yet done", async () => {
    const { f, calls } = fakeFetch([runs(5), jobs(["Check the ref", "completed"], ["Deploy the cloud, admin and artifacts Workers", "in_progress"])]);
    expect(await deployRunning(ghEnv, f)).toBe(true);
    expect(calls.map((c) => c.url)).toEqual([
      "https://api.github.test/repos/o/r/actions/workflows/cloud-deploy.yml/runs?status=in_progress&per_page=10",
      "https://api.github.test/repos/o/r/actions/runs/5/jobs?per_page=100",
    ]);
  });

  it("sees a release's deploy, which runs inside release.yml, and not its other jobs", async () => {
    const { f, calls } = fakeFetch([
      runs(),
      runs(7, 8),
      jobs(["Build (Linux x86_64)", "in_progress"], ["Cloud / Deploy the cloud, admin and artifacts Workers", "completed"], ["Cloud / Check a cloud machine", "queued"]),
      jobs(["Cloud / Deploy the cloud, admin and artifacts Workers", "waiting"]),
    ]);
    expect(await deployRunning(ghEnv, f)).toBe(true);
    expect(calls[1]!.url).toBe("https://api.github.test/repos/o/r/actions/workflows/release.yml/runs?status=in_progress&per_page=10");
    const quiet = fakeFetch([runs(), runs(7), jobs(["Cloud / Deploy the cloud, admin and artifacts Workers", "completed"], ["Cloud / Check a cloud machine", "in_progress"])]);
    expect(await deployRunning(ghEnv, quiet.f)).toBe(false);
  });

  it("says no deploy when GitHub does not say", async () => {
    expect(await deployRunning(ghEnv, fakeFetch([runs(), runs()]).f)).toBe(false);
    expect(await deployRunning(ghEnv, fakeFetch([new Response("no", { status: 500 }), new Response("no", { status: 500 })]).f)).toBe(false);
    expect(await deployRunning({}, fakeFetch([]).f)).toBe(false);
  });
});
