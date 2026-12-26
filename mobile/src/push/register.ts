// Telling the computer where to reach this phone. The person turns notices on
// in Settings; the phone then asks the system for its APNs or FCM token, makes
// push keys, and sends the computer a subscription like a browser's: the
// account host's address for the token, and the public keys. The computer
// seals each notice to those keys, and the account host passes it on unread.
import * as Notifications from "expo-notifications";
import { AndroidImportance as I } from "expo-notifications";
import { Platform } from "react-native";

import { noticeWantStore } from "../account/store";
import type { AccountSession } from "../account/session";
import type { Link } from "../lib/link";
import { forgetKeys, subscriptionKeys } from "./keys";

type Subscription = { endpoint: string; keys: { p256dh: string; auth: string } };

/**
 * Where the account host at `base` takes notices for this phone's token: the
 * token is hex from APNs and as FCM gave it from Firebase. A development
 * build's APNs token comes from the sandbox, and the host must send through it.
 * `live` is a Live Activity's own APNs token (src/live).
 * Null unless `base` is https: the computer takes no other subscription.
 */
export function endpoint(base: string, token: { type: string; data: string }, sandbox: boolean): string | null {
  if (!/^https:\/\/[^/]+/.test(base) || !token.data) return null;
  const root = base.replace(/\/+$/, "");
  if (token.type === "ios") return `${root}/push/v1/${sandbox ? "apns-sandbox" : "apns"}/${token.data.toLowerCase()}`;
  if (token.type === "live") return `${root}/push/v1/${sandbox ? "apns-live-sandbox" : "apns-live"}/${token.data.toLowerCase()}`;
  if (token.type === "android") return `${root}/push/v1/fcm/${encodeURIComponent(token.data)}`;
  return null;
}

/** Whether the person turned notices on on this phone. */
export async function wanted(): Promise<boolean> {
  return (await noticeWantStore.load()) === "1";
}

export type Permission = "granted" | "ask" | "denied";

export async function permission(): Promise<Permission> {
  const p = await Notifications.getPermissionsAsync();
  return p.granted ? "granted" : p.canAskAgain ? "ask" : "denied";
}

/** One channel per kind, so each can be made louder or quiet in Android's settings. */
export async function makeChannels(): Promise<void> {
  if (Platform.OS !== "android") return;
  await Promise.all([
    Notifications.setNotificationChannelAsync("input", { name: "Needs permission or answer", description: "The agent waits for a permission or an answer.", importance: I.HIGH }),
    Notifications.setNotificationChannelAsync("done", { name: "Turn finished", description: "The agent finished its turn.", importance: I.DEFAULT }),
    Notifications.setNotificationChannelAsync("error", { name: "Something went wrong", description: "A turn failed.", importance: I.DEFAULT }),
    Notifications.setNotificationChannelAsync("keychain", { name: "Needs your keychain", description: "Agents in a cloud environment wait for your secrets.", importance: I.HIGH }),
  ]);
}

/** The channel of a notice of this kind. */
export const channelOf = (kind: string) => (["input", "error", "keychain"].includes(kind) ? kind : "done");

/** This phone as a browser's subscription; null when the system gave no token or the keys could not be kept. */
async function subscription(base: string): Promise<Subscription | null> {
  let token: Notifications.DevicePushToken;
  try {
    token = await Notifications.getDevicePushTokenAsync();
  } catch {
    // No Firebase in this build, or APNs said no: nothing to send.
    return null;
  }
  const where = endpoint(base, token, __DEV__);
  const keys = where ? await subscriptionKeys() : null;
  return where && keys ? { endpoint: where, keys } : null;
}

/** `{"subscription": …}` for `POST /push`. */
async function subscriptionBody(base: string): Promise<string | null> {
  const s = await subscription(base);
  return s && JSON.stringify({ subscription: s });
}

/**
 * Tells the account host whether to send its own notices here: that a cloud
 * environment needs the keychain. No computer has to be on for those. One it
 * does not hear is told at the next start.
 */
export async function followAccount(session: AccountSession): Promise<void> {
  try {
    const wants = (await wanted()) && (await permission()) === "granted";
    const s = wants ? await subscription(session.client.base) : null;
    await session.call((c, t) => (s ? c.takeNotices(t, { ...s, kinds: ["keychain"] }) : c.stopNotices(t)));
  } catch {
    // Offline, or signed out meanwhile.
  }
}

/** `POST /push` with `body`; whether the computer took it. */
async function post(link: Link, body: string): Promise<boolean> {
  try {
    const res = await link.fetch("/push", { method: "POST", headers: { "Content-Type": "application/json" }, body });
    return res.ok;
  } catch {
    return false;
  }
}

export type TurnOn = "on" | "denied" | "unavailable" | "unsent";

/** Asks the system, then hands the computer of `link` where to send. */
export async function turnOn(link: Link, base: string): Promise<TurnOn> {
  const asked = await Notifications.requestPermissionsAsync();
  if (!asked.granted) return "denied";
  await makeChannels();
  const body = await subscriptionBody(base);
  if (!body) return "unavailable";
  await noticeWantStore.save("1");
  return (await post(link, body)) ? "on" : "unsent";
}

/** The computer of `link` stops sending to this phone. */
export async function turnOff(link: Link): Promise<boolean> {
  await noticeWantStore.save(null);
  return post(link, JSON.stringify({ subscription: null }));
}

/**
 * A link to a computer came up and said whether it sends notices here
 * (`notifying`, in `/me`): it gets this phone's subscription when the person
 * wants notices, and is told to stop when they don't. Notices follow the
 * computer opened last, as on the page.
 */
export async function linked(link: Link, base: string, notifying: boolean): Promise<void> {
  if (await wanted()) {
    if ((await permission()) !== "granted") return;
    const body = await subscriptionBody(base);
    if (body) await post(link, body);
  } else if (notifying) {
    await post(link, JSON.stringify({ subscription: null }));
  }
}

/** Signed out: no computer may reach this phone any more, and the next sign-in makes new keys. */
export async function forgetPush(): Promise<void> {
  await noticeWantStore.save(null);
  await forgetKeys();
}
