// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { createExecutionContext, env, waitOnExecutionContext } from "cloudflare:test";
import { withEnv } from "cloudflare:workers";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import worker from "../src/index";
import { exceptionEvent, exceptionList, guardClass, guarded, log, MAX_PER_MINUTE, report, resetBudget, routeOf, stackFrames } from "../src/telemetry";
import type { Env } from "../src/util";

/// An event as PostHog's capture API got it.
type Captured = ReturnType<typeof exceptionEvent> & {
  token: string;
  properties: { dropped_before?: number; $exception_list: ReturnType<typeof exceptionList> };
};

/// Fakes PostHog's capture API; returns the events it was sent.
function posthog(status = 200) {
  const events: Captured[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = new Request(input).url;
    if (url !== "https://us.i.posthog.com/i/v0/e/") throw new Error(`unexpected fetch ${url}`);
    events.push(JSON.parse(String(init?.body)));
    return new Response("{}", { status });
  });
  return events;
}

/// What the console was told, with nothing printed.
function quiet(level: "log" | "warn" | "error") {
  // A structured line is one object; anything else is kept as it came.
  const lines: Record<string, unknown>[] = [];
  vi.spyOn(console, level).mockImplementation((...args: unknown[]) => void lines.push((args.length === 1 ? args[0] : args) as Record<string, unknown>));
  return lines;
}

/// Runs `run` as production does, with the project token set.
const configured = <T>(run: () => T) => withEnv({ ...env, POSTHOG_TOKEN: "phc_test" }, run) as T;

/// The sends go on after `report` returns.
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => resetBudget());
afterEach(() => vi.restoreAllMocks());

describe("stack frames", () => {
  it("reads V8's lines, the failing call last", () => {
    const frames = stackFrames(
      ["TypeError: no", "    at inner (file:///srv/index.js:10:5)", "    at async Object.fetch (index.js:20:7)", "    at index.js:30:1", "    at Array.map (<anonymous>)", "    at run (node_modules/dep/x.js:1:2)"].join("\n"),
    );
    expect(frames.map((f) => [f.function, f.filename, f.lineno, f.colno, f.in_app])).toEqual([
      ["run", "node_modules/dep/x.js", 1, 2, false],
      ["Array.map", undefined, undefined, undefined, false],
      ["<anonymous>", "index.js", 30, 1, true],
      ["Object.fetch", "index.js", 20, 7, true],
      ["inner", "file:///srv/index.js", 10, 5, true],
    ]);
    expect(frames[0]).toMatchObject({ platform: "custom", lang: "javascript", resolved: true });
  });

  it("has none for an error without a stack", () => {
    expect(stackFrames(undefined)).toEqual([]);
    expect(stackFrames("Error: just a message")).toEqual([]);
  });
});

describe("the exception list", () => {
  it("has the error first and each cause after it", () => {
    const list = exceptionList(new RangeError("outer", { cause: new TypeError("inner", { cause: "a string" }) }), true);
    expect(list.map((e) => [e.type, e.value])).toEqual([
      ["RangeError", "outer"],
      ["TypeError", "inner"],
      ["Error", "a string"],
    ]);
    expect(list[0]!.mechanism).toEqual({ type: "generic", handled: true, synthetic: false, exception_id: 0 });
    expect(list[1]!.mechanism).toEqual({ type: "chained", source: "cause", synthetic: false, exception_id: 1, parent_id: 0 });
    expect(list[2]!.mechanism.synthetic).toBe(true);
    expect(list[0]!.stacktrace!.frames.length).toBeGreaterThan(0);
    expect(list[2]!.stacktrace).toBeUndefined();
  });

  it("describes what was thrown without being an Error", () => {
    expect(exceptionList({ code: 7 }, false)).toEqual([{ type: "Error", value: '{"code":7}', mechanism: { type: "generic", handled: false, synthetic: true, exception_id: 0 } }]);
  });

  it("stops at a cause that points back at its error", () => {
    const a = new Error("a");
    a.cause = a;
    expect(exceptionList(a, true).length).toBeLessThan(10);
  });
});

describe("the route of a path", () => {
  it("keeps the names and replaces what names one thing", () => {
    expect(routeOf("/teams/0123abcd/channels/9f/messages")).toBe("/teams/:id/channels/:id/messages");
    expect(routeOf("/auth/github/callback")).toBe("/auth/github/callback");
    expect(routeOf("/api/shares/abcdefghijklmnopqrstuvwxyz")).toBe("/api/shares/:id");
    expect(routeOf("/users/Ada")).toBe("/users/:id");
    expect(routeOf("/")).toBe("/");
  });
});

describe("the exception event", () => {
  it("names the Worker and nobody else", () => {
    const event = exceptionEvent({ service: "arakun-cloud", message: "snapshot failed", error: new Error("no"), fields: { label: "m1", distinct_id: "someone" }, handled: true, at: Date.parse("2026-12-06T10:00:00Z") });
    expect(event).toMatchObject({
      event: "$exception",
      timestamp: "2026-12-06T10:00:00.000Z",
      properties: { distinct_id: "arakun-cloud", service: "arakun-cloud", message: "snapshot failed", label: "m1", $process_person_profile: false, $geoip_disable: true, $exception_level: "error" },
    });
    expect(event.properties["$exception_list"]).toHaveLength(1);
  });
});

describe("reporting an error", () => {
  it("writes one log with fields and posts the exception", async () => {
    const events = posthog();
    const lines = quiet("error");
    configured(() => report("snapshot failed", new TypeError("no disk"), { label: "m1" }));
    await settle();
    expect(lines).toHaveLength(1);
    expect(lines[0]).toMatchObject({ message: "snapshot failed", label: "m1", "exception.type": "TypeError", "exception.message": "no disk" });
    expect(lines[0]!["exception.stacktrace"]).toContain("TypeError: no disk");
    expect(events).toHaveLength(1);
    expect(events[0]).toMatchObject({ token: "phc_test", event: "$exception", properties: { message: "snapshot failed", label: "m1", service: "arakun-cloud" } });
    expect(events[0]!.properties.$exception_list[0]).toMatchObject({ type: "TypeError", value: "no disk", mechanism: { handled: true } });
  });

  it("only logs without the project token", async () => {
    const events = posthog();
    const lines = quiet("error");
    report("snapshot failed", new Error("no"));
    await settle();
    expect(lines).toHaveLength(1);
    expect(events).toEqual([]);
  });

  it("does not report its own failure to send", async () => {
    const events = posthog(503);
    quiet("error");
    const warnings = quiet("warn");
    configured(() => report("snapshot failed", new Error("no")));
    await settle();
    expect(events).toHaveLength(1);
    expect(warnings).toEqual([{ message: "telemetry: PostHog refused an exception", status: 503 }]);
  });

  it("holds back a burst and says how many it left out", async () => {
    const events = posthog();
    const lines = quiet("error");
    vi.useFakeTimers({ toFake: ["Date"], now: Date.parse("2026-12-06T10:00:00Z") });
    try {
      configured(() => {
        for (let i = 0; i < MAX_PER_MINUTE + 3; i++) report("the database is down", new Error("no"));
      });
      vi.setSystemTime(Date.parse("2026-12-06T10:01:00Z"));
      configured(() => report("the database is down", new Error("no")));
    } finally {
      vi.useRealTimers();
    }
    await settle();
    // Every one is still logged.
    expect(lines).toHaveLength(MAX_PER_MINUTE + 4);
    expect(events).toHaveLength(MAX_PER_MINUTE + 1);
    expect(events[0]!.properties.dropped_before).toBeUndefined();
    expect(events.at(-1)!.properties.dropped_before).toBe(3);
  });
});

describe("structured logs", () => {
  it("writes the message and the fields as one object", () => {
    const warnings = quiet("warn");
    log.warn("Pushover answered an error", { status: 500 });
    expect(warnings).toEqual([{ message: "Pushover answered an error", status: 500 }]);
  });
});

describe("entry points", () => {
  it("reports what one throws as not handled, and throws it on", async () => {
    const events = posthog();
    quiet("error");
    await expect(configured(() => guarded("the daily cron failed", async () => Promise.reject(new Error("boom"))))).rejects.toThrow("boom");
    await settle();
    expect(events[0]!.properties).toMatchObject({ message: "the daily cron failed" });
    expect(events[0]!.properties.$exception_list[0]!.mechanism.handled).toBe(false);
  });

  it("guards the entry points a class defines, and only those", async () => {
    class Thing {
      n = 2;
      async alarm(): Promise<void> {
        throw new Error(`alarm ${this.n}`);
      }
      async fetch(by: number): Promise<number> {
        return this.n * by;
      }
      helper(): void {
        throw new Error("not an entry point");
      }
    }
    guardClass(Thing, "thing");
    const lines = quiet("error");
    const thing = new Thing();
    expect(await thing.fetch(3)).toBe(6);
    await expect(thing.alarm()).rejects.toThrow("alarm 2");
    expect(() => thing.helper()).toThrow("not an entry point");
    expect(lines.map((l) => l.message)).toEqual(["thing alarm failed"]);
    expect("webSocketMessage" in thing).toBe(false);
  });
});

describe("the cloud Worker", () => {
  /// A database that fails every query.
  const broken = { ...env, POSTHOG_TOKEN: "phc_test", DB: { withSession: () => ({ getBookmark: () => null, prepare: () => { throw new Error("D1 is down"); } }) } } as unknown as Env;

  it("answers 500 and reports the error with the request's method and route", async () => {
    const events = posthog();
    quiet("error");
    const ctx = createExecutionContext();
    const res = await configured(() => worker.fetch(new Request("https://app.example/sessions/0123456789abcdef0123456789abcdef?secret=1", { method: "DELETE", headers: { Authorization: `Bearer ${"t".repeat(43)}` } }), broken, ctx));
    await waitOnExecutionContext(ctx);
    await settle();
    expect(res.status).toBe(500);
    expect(events).toHaveLength(1);
    expect(events[0]!.properties).toMatchObject({ message: "request failed", method: "DELETE", route: "/sessions/:id" });
    expect(events[0]!.properties.$exception_list[0]).toMatchObject({ value: "D1 is down", mechanism: { handled: false } });
    expect(JSON.stringify(events[0])).not.toContain("secret");
  });
});
