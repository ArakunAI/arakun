// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Notices to the staff's phones through Pushover. Each one is sent by the
// Pushover application whose token is PUSHOVER_TOKEN to the user or group
// whose key is PUSHOVER_USER; a group key reaches every staff member in it.
// Without either, nothing is sent.

import { discard, type Env } from "./util";
import { log } from "./telemetry";

const API = "https://api.pushover.net/1/messages.json";
const TIMEOUT_MS = 10_000;

/// Pushover's priorities: -2 lowest (no notice), -1 quiet, 0 normal (sound),
/// 1 high (also in the user's quiet hours). 2, an emergency that repeats until
/// it is acknowledged, is left out.
export type Priority = -2 | -1 | 0 | 1;

export interface Notice {
  title: string;
  message: string;
  priority: Priority;
  /// Opened from the notice.
  url?: string;
}

export function pushoverConfigured(env: Env): boolean {
  return Boolean(env.PUSHOVER_TOKEN && env.PUSHOVER_USER);
}

/// Sends one notice and says whether Pushover took it. A failure is logged by
/// its status only, never with the token or the key.
export async function publish(env: Env, notice: Notice): Promise<boolean> {
  const token = env.PUSHOVER_TOKEN;
  const user = env.PUSHOVER_USER;
  if (!token || !user) return false;
  const form = new URLSearchParams({ token, user, title: notice.title, message: notice.message, priority: String(notice.priority) });
  if (notice.url) form.set("url", notice.url);
  try {
    const res = await fetch(API, { method: "POST", redirect: "manual", body: form, signal: AbortSignal.timeout(TIMEOUT_MS) });
    await discard(res);
    if (!res.ok) log.warn("Pushover answered an error", { status: res.status });
    return res.ok;
  } catch {
    log.warn("Pushover could not be reached");
    return false;
  }
}
