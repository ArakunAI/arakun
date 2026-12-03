// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Notices to the staff's phones through Arakun's own ntfy server
// (cloud/ntfy, at NTFY_URL). Each one goes to NTFY_TOPIC as the user whose
// token is NTFY_TOKEN, which needs write access to that topic. Without the URL
// or the token, nothing is sent.

import { discard, type Env } from "./util";

/// The topic when NTFY_TOPIC is unset.
export const DEFAULT_TOPIC = "arakun-alerts";
const TIMEOUT_MS = 10_000;

/// ntfy's priorities: 1 min, 2 low, 3 default, 4 high, 5 max. A phone
/// buzzes from 4 on.
export type Priority = 1 | 2 | 3 | 4 | 5;

export interface Notice {
  title: string;
  message: string;
  priority: Priority;
  /// ntfy tags; a tag that is an emoji name shows as that emoji.
  tags?: string[];
  /// Opened when the notice is tapped.
  click?: string;
}

export function ntfyConfigured(env: Env): boolean {
  return Boolean(env.NTFY_URL && env.NTFY_TOKEN);
}

/// Sends one notice and says whether ntfy took it. A failure is logged by its
/// status only, never with the token.
export async function publish(env: Env, notice: Notice): Promise<boolean> {
  const url = env.NTFY_URL;
  const token = env.NTFY_TOKEN;
  if (!url || !token) return false;
  try {
    // JSON to the root, not headers to the topic: a title in a header must be
    // ASCII.
    const res = await fetch(url.replace(/\/+$/, "") + "/", {
      method: "POST",
      redirect: "manual",
      headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
      body: JSON.stringify({ topic: env.NTFY_TOPIC || DEFAULT_TOPIC, ...notice }),
      signal: AbortSignal.timeout(TIMEOUT_MS),
    });
    await discard(res);
    if (!res.ok) console.warn(`ntfy answered ${res.status}`);
    return res.ok;
  } catch {
    console.warn("ntfy could not be reached");
    return false;
  }
}
