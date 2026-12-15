// Crash reports, sent to Arakun's PostHog project only after the person says
// yes, as the desktop sends its own (src/telemetry.rs).
//
// Only the crash goes, from JavaScript or native code: its type, its message
// without links, paths, emails or tokens, the stack trace, and the app,
// system and device model. No screens,
// taps, sessions or usage, no person profile, no location, and never a
// prompt, a message or code. The answer is kept on this phone and changed in
// Settings. Development builds send nothing.
import { PostHog } from "posthog-react-native";
import { useSyncExternalStore } from "react";
import { Platform } from "react-native";

import { crashConsentStore } from "../account/store";

/** The project token: write-only, so it is safe in the app. The desktop's. */
const KEY = "phc_kXKrLfaWumKa3mfXcFVBCRpyKa6DZiUv7hCkQW2epLQZ";
const HOST = "https://us.i.posthog.com";

/** The event's own fields that go: the crash, where in the code, and the app, system and device model. */
const KEPT = new Set([
  "$exception_list",
  "$exception_level",
  "$exception_source",
  "$exception_fingerprint",
  "$lib",
  "$lib_version",
  "$app_name",
  "$app_version",
  "$app_build",
  "$os_name",
  "$os_version",
  "$device_type",
  "$device_model",
  "$device_manufacturer",
  "$process_person_profile",
  "$geoip_disable",
]);
/** The fields of one exception in `$exception_list` that go. */
const KEPT_IN_EXCEPTION = new Set([
  "type",
  "value",
  "module",
  "mechanism",
  "stacktrace",
  "thread_id",
]);
const MOST_MESSAGE = 300;

// In this order: a link holds paths and tokens of its own.
const RULES: [RegExp, string][] = [
  [/[A-Za-z][A-Za-z0-9+.-]*:\/\/[^\s"'<>]+/g, "<url>"],
  [/[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)+/g, "<email>"],
  [/(~|\.{1,2})?\/[^\s:"'<>]+/g, "<path>"],
  [/[A-Za-z0-9_+=-]{24,}/g, "<secret>"],
];

/** A message without what could be someone's data: links, emails, paths and anything shaped like a key, then cut short. */
export function scrub(message: string): string {
  const s = RULES.reduce((m, [re, mark]) => m.replace(re, mark), message);
  return s.length > MOST_MESSAGE ? `${s.slice(0, MOST_MESSAGE)}…` : s;
}

/** `properties` cut down to the kept fields, with every exception's message scrubbed. */
export function clean(
  properties: Record<string, unknown>,
): Record<string, unknown> {
  const out = Object.fromEntries(
    Object.entries(properties).filter(([k]) => KEPT.has(k)),
  );
  const list = out.$exception_list;
  if (Array.isArray(list)) {
    out.$exception_list = list.map((e: Record<string, unknown>) => {
      const kept = Object.fromEntries(
        Object.entries(e ?? {}).filter(([k]) => KEPT_IN_EXCEPTION.has(k)),
      );
      if (typeof kept.value === "string") kept.value = scrub(kept.value);
      return kept;
    });
  }
  return out;
}

/** What a later SDK might start to send is dropped: only crashes go, cleaned. */
export function onlyCrashes<
  E extends { event: string; properties?: Record<string, unknown> },
>(event: E | null): E | null {
  if (!event || event.event !== "$exception") return null;
  return { ...event, properties: clean(event.properties ?? {}) };
}

/**
 * What the SDK catches itself. Native crashes come through
 * @posthog/react-native-plugin and skip `before_send`: only modules/crash
 * filters them, natively. iOS leaves that module out until it builds
 * (ARAKUN-1311, `expo.autolinking.apple.exclude`), so iOS sends none.
 */
export function autocapture(os: string) {
  return {
    uncaughtExceptions: true,
    unhandledRejections: true,
    console: false,
    nativeCrashes: os !== "ios",
    androidNdkCrashes: true,
  };
}

type Consent = boolean | null | undefined;
let consent: Consent;
let client: { optIn(): void; optOut(): void } | null = null;
const listeners = new Set<() => void>();

function apply(): void {
  if (__DEV__) return;
  if (consent !== true) {
    client?.optOut();
    return;
  }
  if (client) return client.optIn();
  // Made only once the person agreed: nothing of the SDK runs before.
  const ph = new PostHog(KEY, {
    host: HOST,
    errorTracking: { autocapture: autocapture(Platform.OS) },
    captureAppLifecycleEvents: false,
    // With the native plugin in, the SDK would also hand PostHog this phone's
    // push token and its notice taps.
    capturePushNotificationSubscriptions: false,
    capturePushNotificationOpened: false,
    personProfiles: "never",
    disableGeoip: true,
    preloadFeatureFlags: false,
    disableRemoteConfig: true,
    disableSurveys: true,
    before_send: onlyCrashes,
  });
  ph.optIn();
  client = ph;
}

/** Reads the answer at launch and starts sending when it is yes. */
export async function startCrashReports(): Promise<void> {
  const kept = await crashConsentStore.load();
  consent = kept === "1" ? true : kept === "0" ? false : null;
  listeners.forEach((fn) => fn());
  apply();
}

export async function setCrashReports(yes: boolean): Promise<void> {
  consent = yes;
  listeners.forEach((fn) => fn());
  await crashConsentStore.save(yes ? "1" : "0");
  apply();
}

/** The answer: undefined while it is read, null before it was given. */
export function useCrashConsent(): Consent {
  return useSyncExternalStore(
    (fn) => {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    () => consent,
  );
}
