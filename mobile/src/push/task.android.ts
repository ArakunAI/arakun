// Android hears a notice as a Firebase data message with the computer's
// sealed notice in `e`, also with the app's process gone: expo-notifications
// then starts this task without a screen. It opens the notice with this
// phone's keys and shows it, with buttons when it can be answered; a button
// pressed comes back here too. Anything that does not open is dropped
// without a word, and nothing of it is logged. A notice also updates the list
// the home screen widget and the Wear OS Tile draw.
import * as Notifications from "expo-notifications";
import * as TaskManager from "expo-task-manager";

import { ArakunWidgets } from "../../modules/widgets";
import type { WatchSnapshot } from "../watch/format";
import { wakeWatchWidgets } from "../watch/widgets";
import { patch } from "../widgets/patch";

import { keptKeys } from "./keys.android";
import { actions, category, readNotice, subject, subtitle, type PushNotice } from "./notice";
import { allows, answer } from "./notices";
import { isOnScreen } from "./onScreen";
import { channelOf, makeChannels, wanted } from "./register";
import { openSealed } from "./webpush";

export const NOTICE_TASK = "arakun-notice";

/** The sealed notice in a data message: as Firebase gave its fields, or as one JSON string. */
export function sealedOf(data: Record<string, unknown> | undefined): string | null {
  if (!data) return null;
  if (typeof data.e === "string") return data.e;
  if (typeof data.dataString !== "string") return null;
  try {
    const e = (JSON.parse(data.dataString) as Record<string, unknown>).e;
    return typeof e === "string" ? e : null;
  } catch {
    return null;
  }
}

/**
 * The kept list with notice `n`'s session as it says, at unix second `at`,
 * handed to the home screen widget and the watch. A list that can't be read,
 * or a notice that changes nothing, leaves both alone.
 */
export function patchWidgets(n: Pick<PushNotice, "kind" | "session" | "title" | "body">, at: number): void {
  const kept = ArakunWidgets?.get();
  if (!kept) return;
  let list: WatchSnapshot;
  try {
    list = JSON.parse(kept) as WatchSnapshot;
  } catch {
    return;
  }
  const next = patch(list, n, at);
  if (!next) return;
  ArakunWidgets?.set(JSON.stringify(next));
  wakeWatchWidgets(next);
}

/** What a tap opens. */
function about(n: PushNotice): Record<string, string> {
  if (n.session) return { session: n.session };
  if (n.environment) return { environment: n.environment };
  return { automation: n.automation ?? "", ...(n.computer ? { computer: n.computer } : {}) };
}

async function show(n: PushNotice): Promise<void> {
  await makeChannels();
  let categoryIdentifier: string | undefined;
  if (n.ask) {
    categoryIdentifier = category(n.ask);
    await Notifications.setNotificationCategoryAsync(
      categoryIdentifier,
      actions(n.ask).map((a) => ({
        identifier: a.id,
        buttonTitle: a.title,
        textInput: a.typed ? { placeholder: "Your answer", submitButtonTitle: "Send" } : undefined,
        // Allowing opens the app, so Android asks to unlock first (notices.ts `allows`).
        options: { opensAppToForeground: a.unlock, isAuthenticationRequired: a.unlock, isDestructive: a.destructive },
      })),
    );
  }
  // One notice per session, environment or automation: the newest says what is left to do.
  await Notifications.scheduleNotificationAsync({
    identifier: subject(n),
    content: {
      title: n.title || "Arakun",
      subtitle: subtitle(n.env, n.secs) || undefined,
      body: n.body,
      data: { ...about(n), kind: n.kind, ...(n.ask ? { ask: n.ask } : {}) },
      categoryIdentifier,
    },
    trigger: { channelId: channelOf(n.kind) },
  });
}

TaskManager.defineTask<Notifications.NotificationTaskPayload>(NOTICE_TASK, async ({ data, error }) => {
  if (error || !data) return;
  if ("actionIdentifier" in data) {
    // An allowing button opened the app, which answers it once unlocked.
    if (data.actionIdentifier !== Notifications.DEFAULT_ACTION_IDENTIFIER && !allows(data)) await answer(data);
    return;
  }
  const e = sealedOf(data.data);
  // Only keys already made: a notice can only be sealed to those. Turned off
  // here before the computer heard: say nothing.
  const keys = e ? await keptKeys() : null;
  if (!e || !keys || !(await wanted())) return;
  let n: PushNotice | null;
  try {
    n = readNotice(openSealed(e, keys));
  } catch {
    return;
  }
  if (!n) return;
  patchWidgets(n, Math.floor(Date.now() / 1000));
  if (!n.session || !isOnScreen(n.session)) await show(n);
});

void Notifications.registerTaskAsync(NOTICE_TASK).catch(() => {});
