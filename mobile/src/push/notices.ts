// Notices on iOS and Android once they are shown: a tap opens the session, a
// button answers it (answer.ts), and one about the session on screen stays
// quiet. iOS shows them from its notification service extension; Android
// from task.android.ts.
import * as Notifications from "expo-notifications";
import { Platform } from "react-native";

import { AccountClient } from "../account/client";
import { loadPicked, pickedComputer, type Computer } from "../account/picked";
import { relayLink } from "../account/relay";
import { AccountSession } from "../account/session";
import { pickedComputerStore, secureSessionStore } from "../account/store";
import { answerFromNotice, keepsButtons, sentence, type AnswerDeps, type Outcome } from "./answer";
import { actions, readAsk, type NoticeAsk } from "./notice";
import { isOnScreen } from "./onScreen";
import { channelOf } from "./register";

/** What a shown notice carries for a tap or a button. */
export interface NoticeData {
  /** Empty when it is about an environment or an automation. */
  session: string;
  /** The label of a cloud environment. */
  environment?: string;
  /** The id of an automation, and the label of the computer that has it. */
  automation?: string;
  computer?: string;
  kind: string;
  ask?: unknown;
  /** What the computer said, kept once an answer's outcome is shown above it. */
  said?: string;
}

export function noticeData(raw: unknown): NoticeData | null {
  const d = raw && typeof raw === "object" ? (raw as Record<string, unknown>) : null;
  const session = typeof d?.session === "string" ? d.session : "";
  const environment = typeof d?.environment === "string" && !session ? d.environment : "";
  const automation = typeof d?.automation === "string" && !session && !environment ? d.automation : "";
  if (!d || !(session || environment || automation)) return null;
  const computer = automation && typeof d.computer === "string" ? d.computer : "";
  return { session, ...(environment ? { environment } : {}), ...(automation ? { automation } : {}), ...(computer ? { computer } : {}), kind: typeof d.kind === "string" ? d.kind : "", ask: d.ask, said: typeof d.said === "string" ? d.said : undefined };
}

/** The account as a background wake finds it: read from the Keychain or the Keystore. */
export function accountDeps(): AnswerDeps {
  const ready = Promise.all([AccountSession.open(new AccountClient(), secureSessionStore), loadPicked(pickedComputerStore)]).then(([s]) => s);
  let session: AccountSession | null = null;
  return {
    async computers() {
      session = await ready;
      if (!session.signedIn) return null;
      return (await session.call((c, t) => c.machines(t))) as Computer[];
    },
    last: () => pickedComputer()?.label ?? null,
    // Only called after `computers`, which holds the session.
    open: (c) => relayLink(c, session!.client.base, () => session?.token ?? null),
  };
}

/** Says how an answer went on the notice it came from: gone once answered, otherwise in place of it, without a sound. */
export async function showOutcome(n: Notifications.Notification, data: NoticeData, o: Outcome): Promise<void> {
  const id = n.request.identifier;
  const said = sentence(o);
  if (!said) return Notifications.dismissNotificationAsync(id);
  const c = n.request.content;
  const body = data.said ?? c.body ?? "";
  const keep = keepsButtons(o);
  await Notifications.scheduleNotificationAsync({
    identifier: id,
    content: {
      title: c.title ?? "Arakun",
      subtitle: c.subtitle ?? undefined,
      body: keep ? `${said}\n${body}` : said,
      // Nothing left to answer: a tap still opens the session.
      data: keep ? { ...data, said: body } : { session: data.session, kind: data.kind },
      categoryIdentifier: keep ? (c.categoryIdentifier ?? undefined) : undefined,
      sound: false,
    },
    trigger: Platform.OS === "android" ? { channelId: channelOf(data.kind) } : null,
  });
}

/**
 * Whether the button pressed lets the agent go ahead, so the phone must be
 * unlocked first. Android can't ask for that from a notice's button
 * (expo-notifications' `isAuthenticationRequired` is iOS only), so there the
 * button opens the app, which asks, and the app sends the answer.
 */
export function allows(response: Notifications.NotificationResponse): boolean {
  const ask = readAsk(noticeData(response.notification.request.content.data)?.ask);
  return !!ask && actions(ask).some((a) => a.id === response.actionIdentifier && a.unlock);
}

/** A button pressed on `n`: the answer goes to the computer, and the notice says how it went. */
export async function answer(response: Notifications.NotificationResponse): Promise<void> {
  const n = response.notification;
  const data = noticeData(n.request.content.data);
  const ask: NoticeAsk | null = data ? readAsk(data.ask) : null;
  if (!data || !ask) return;
  const o = await answerFromNotice({ session: data.session, ask, action: response.actionIdentifier, typed: response.userText }, accountDeps());
  await showOutcome(n, data, o);
}

/**
 * Starts listening; `open` shows a session, an environment or an automation. Called once the app's screens
 * are up. A tap that launched the app comes as the last response.
 */
export function startNotices(open: (to: NoticeData) => void): () => void {
  Notifications.setNotificationHandler({
    handleNotification: async (n) => {
      const data = noticeData(n.request.content.data);
      // Android hears the sealed push itself, which has nothing to show.
      const show = !!data && !(data.session && isOnScreen(data.session));
      return { shouldShowBanner: show, shouldShowList: show, shouldPlaySound: show, shouldSetBadge: false };
    },
  });
  const handle = (r: Notifications.NotificationResponse) => {
    const data = noticeData(r.notification.request.content.data);
    if (!data) return;
    if (r.actionIdentifier === Notifications.DEFAULT_ACTION_IDENTIFIER) {
      open(data);
      void Notifications.dismissNotificationAsync(r.notification.request.identifier);
    } else if (Platform.OS === "ios" || allows(r)) {
      // Android answers the other buttons in its background task, which hears them too.
      void answer(r);
    }
  };
  const sub = Notifications.addNotificationResponseReceivedListener(handle);
  const last = Notifications.getLastNotificationResponse();
  if (last) {
    handle(last);
    Notifications.clearLastNotificationResponse();
  }
  return () => sub.remove();
}
