// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// What the Workers tell PostHog when something goes wrong. The cloud, admin,
// artifacts and canvas Workers share this file.
//
// Logs already reach PostHog Logs through the account's `posthog-logs`
// destination (cloudflare.config.ts). `log` writes each one as an object, so its
// fields can be filtered on. `report` writes an error that way and also posts
// it as a `$exception` event, so PostHog's error tracking groups it into an
// issue with its stack. Nothing is posted until POSTHOG_TOKEN is set, which
// only production has.
//
// An event names the Worker, the error and the fields its caller gave, the
// same ones the log line has. Its distinct_id is the Worker, never an account,
// and PostHog makes no person profile and no location from it. Where a message
// could quote a customer (a mail address, what Linear said), the caller logs a
// reason with `log.error` and reports no error.

import { env, waitUntil } from "cloudflare:workers";

export type Fields = Record<string, string | number | boolean | null | undefined>;

/// The Worker's name in what it sends, as `service.name` has it on its logs
/// and metrics. The entry module of each other Worker sets its own.
let service = "arakun-cloud";

export function nameService(name: string): void {
  service = name;
}

function write(level: "log" | "warn" | "error", message: string, fields?: Fields): void {
  console[level]({ ...fields, message });
}

/// One log line: a fixed message, and what varies in named fields.
export const log = {
  info: (message: string, fields?: Fields) => write("log", message, fields),
  warn: (message: string, fields?: Fields) => write("warn", message, fields),
  error: (message: string, fields?: Fields) => write("error", message, fields),
};

/// An error log with the error's type, message and stack, and an exception in
/// PostHog. `handled` is false where nothing caught the error before the
/// entry point. Never throws: a failure to report must not become the
/// caller's failure.
export function report(message: string, error: unknown, fields?: Fields, handled = true): void {
  try {
    const [first] = exceptionList(error, handled);
    const stack = error instanceof Error ? error.stack : undefined;
    write("error", message, { ...fields, "exception.type": first?.type, "exception.message": first?.value, "exception.stacktrace": stack });
    post(exceptionEvent({ service, message, error, fields, handled, at: Date.now() }));
  } catch (e) {
    console.error("telemetry: could not report", message, e);
  }
}

/// Runs an entry point. What it throws is reported as not handled and thrown
/// on, so the runtime still counts the invocation as failed.
export async function guarded<T>(what: string, run: () => T | Promise<T>, fields?: Fields): Promise<T> {
  try {
    return await run();
  } catch (e) {
    report(what, e, fields, false);
    throw e;
  }
}

/// The entry points of a Durable Object or a WorkerEntrypoint.
const ENTRY_POINTS = ["fetch", "alarm", "webSocketMessage", "webSocketClose", "webSocketError"];

/// Puts `guarded` around the entry points a class defines. An alarm or a
/// socket handler that throws has no caller to tell, so without this its
/// error is only a line in the runtime's log.
export function guardClass(object: { prototype: object }, name: string): void {
  const proto = object.prototype as Record<string, unknown>;
  for (const method of ENTRY_POINTS) {
    const original = proto[method];
    if (!Object.hasOwn(proto, method) || typeof original !== "function") continue;
    proto[method] = function (this: unknown, ...args: unknown[]) {
      return guarded(`${name} ${method} failed`, () => original.apply(this, args) as unknown);
    };
  }
}

/// A request's method and route, for `report` and `guarded`.
export function requestFields(request: Request): Fields {
  return { method: request.method, route: routeOf(new URL(request.url).pathname) };
}

/// The path with `:id` in place of each segment that names one thing: one
/// with a digit or a capital in it, or longer than a word. Errors on
/// /teams/<id>/channels/<id> then count as one route, and the IDs stay out of
/// the event. A name of plain lower-case letters stays as it is.
export function routeOf(pathname: string): string {
  return pathname
    .split("/")
    .map((segment) => (/[0-9A-Z%]/.test(segment) || segment.length > 24 ? ":id" : segment))
    .join("/");
}

interface Frame {
  platform: "custom";
  lang: "javascript";
  function: string;
  filename?: string;
  lineno?: number;
  colno?: number;
  in_app: boolean;
  resolved: true;
}

interface Exception {
  type: string;
  value: string;
  mechanism: { type: "generic" | "chained"; handled?: boolean; synthetic: boolean; exception_id: number; parent_id?: number; source?: "cause" };
  stacktrace?: { type: "raw"; frames: Frame[] };
}

/// A chain of causes longer than this is cut: a cause may point back at its
/// own error.
const MAX_CAUSES = 5;
const MAX_FRAMES = 50;

/// The error and its causes as PostHog's `$exception_list`: the error first,
/// each cause after the error it explains.
export function exceptionList(error: unknown, handled: boolean): Exception[] {
  const list: Exception[] = [];
  let current: unknown = error;
  while (current !== undefined && current !== null && list.length <= MAX_CAUSES) {
    const id = list.length;
    const isError = current instanceof Error;
    const exception: Exception = {
      type: isError ? (current as Error).name || "Error" : "Error",
      value: isError ? (current as Error).message : text(current),
      // Thrown as something other than an Error: there is no stack to show.
      mechanism: id === 0 ? { type: "generic", handled, synthetic: !isError, exception_id: 0 } : { type: "chained", source: "cause", synthetic: !isError, exception_id: id, parent_id: id - 1 },
    };
    const frames = isError ? stackFrames((current as Error).stack) : [];
    if (frames.length > 0) exception.stacktrace = { type: "raw", frames };
    list.push(exception);
    current = isError ? (current as Error).cause : undefined;
  }
  return list;
}

function text(value: unknown): string {
  if (typeof value === "string") return value;
  try {
    return JSON.stringify(value) ?? String(value);
  } catch {
    return String(value);
  }
}

const NAMED = /^(.+?) \((.+)\)$/;
const PLACE = /^(.*):(\d+):(\d+)$/;

/// V8's stack as PostHog's frames, the failing call last, as its own SDKs
/// send them. `resolved` is set: the bundle is not minified, so the names are
/// the code's own and there is nothing to look up.
export function stackFrames(stack: string | undefined): Frame[] {
  const frames: Frame[] = [];
  for (const line of (stack ?? "").split("\n")) {
    const at = /^\s*at (?:async )?(.+)$/.exec(line)?.[1];
    if (!at) continue;
    const named = NAMED.exec(at);
    const place = PLACE.exec(named ? named[2]! : at);
    const frame: Frame = { platform: "custom", lang: "javascript", function: named ? named[1]! : "<anonymous>", in_app: false, resolved: true };
    if (place) {
      frame.filename = place[1]!;
      frame.lineno = Number(place[2]);
      frame.colno = Number(place[3]);
      frame.in_app = !/node_modules|^(node|cloudflare):/.test(frame.filename);
    }
    frames.push(frame);
    if (frames.length === MAX_FRAMES) break;
  }
  return frames.reverse();
}

interface Reported {
  service: string;
  message: string;
  error: unknown;
  fields?: Fields;
  handled: boolean;
  /// Milliseconds.
  at: number;
}

/// The `$exception` event of PostHog's capture API, without the project token.
export function exceptionEvent(r: Reported) {
  return {
    event: "$exception",
    timestamp: new Date(r.at).toISOString(),
    properties: {
      ...r.fields,
      message: r.message,
      service: r.service,
      distinct_id: r.service,
      $process_person_profile: false,
      $geoip_disable: true,
      $exception_level: "error",
      $exception_list: exceptionList(r.error, r.handled),
    } as Record<string, unknown>,
  };
}

/// At most this many exceptions a minute leave one isolate. When a binding is
/// down every request fails the same way, and the issue needs no event for
/// each. The next event that goes says how many did not.
export const MAX_PER_MINUTE = 30;
const budget = { since: 0, sent: 0, dropped: 0 };

/// Whether one more event may go now; counts it either way.
function mayPost(at: number): boolean {
  if (at - budget.since >= 60_000) {
    budget.since = at;
    budget.sent = 0;
  }
  if (budget.sent >= MAX_PER_MINUTE) {
    budget.dropped += 1;
    return false;
  }
  budget.sent += 1;
  return true;
}

/// For the tests: an isolate that has sent nothing.
export function resetBudget(): void {
  budget.since = 0;
  budget.sent = 0;
  budget.dropped = 0;
}

function post(event: ReturnType<typeof exceptionEvent>): void {
  const { POSTHOG_TOKEN: token, POSTHOG_HOST: host } = env as { POSTHOG_TOKEN?: string; POSTHOG_HOST?: string };
  if (!token || !mayPost(Date.now())) return;
  if (budget.dropped > 0) {
    event.properties["dropped_before"] = budget.dropped;
    budget.dropped = 0;
  }
  // No `report` in here: a failure to send must not try to send itself.
  const sending = fetch(`${host ?? "https://us.i.posthog.com"}/i/v0/e/`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ token, ...event }),
  }).then(
    async (res) => {
      await res.body?.cancel();
      if (!res.ok) log.warn("telemetry: PostHog refused an exception", { status: res.status });
    },
    () => log.warn("telemetry: PostHog could not be reached"),
  );
  try {
    waitUntil(sending);
  } catch {
    // Outside a request there is nothing to hold open: the send runs for as
    // long as the isolate does.
  }
}
