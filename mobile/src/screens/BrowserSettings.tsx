// The page's own rows in Settings: notices through the browser's push service,
// and, on the computer's own server, letting go of the pairing. iOS and
// Android ask the system for notices instead (PhoneNotices in Settings.tsx).
import { useRouter } from "expo-router";
import { useReducer, useState } from "react";

import { setPaired } from "../account/paired";
import { activeLink, api, setActiveLink } from "../lib/api";
import { useLink } from "../lib/link";
import { notifyState, subscribePush } from "../lib/push";
import { setPairMessage } from "../lib/start";
import { forgetToken } from "../lib/token";
import { Button, Row, toast } from "../ui";

/** An iPhone or iPad tab of Safari, where only a home-screen app may have notices. */
function appleTab(): boolean {
  return "standalone" in navigator && (navigator as { standalone?: boolean }).standalone === false && navigator.maxTouchPoints > 0;
}

/** Whether this browser is told when an agent needs the person, and how to turn it on. */
export function BrowserNotices() {
  const pushKey = useLink((s) => s.pushKey);
  const notifying = useLink((s) => !!s.me?.notifying);
  const [busy, setBusy] = useState(false);
  const [, redraw] = useReducer((n: number) => n + 1, 0);
  const state = notifyState();

  const turnOn = async () => {
    setBusy(true);
    try {
      if ((await Notification.requestPermission()) !== "granted") return;
      await subscribePush(pushKey);
      toast("You will be told when the agent needs you");
    } catch {
      toast("Could not turn notifications on");
    } finally {
      setBusy(false);
      redraw();
    }
  };

  if (state === "on" && notifying)
    return <Row icon="notification01" title="Notifications in this browser" detail="On. The switches below say which ones the computer sends." />;
  if (state === "on" || state === "off")
    return (
      <Row
        icon="notification01"
        title="Notifications in this browser"
        detail="For permissions, questions, finished turns and errors."
        trailing={<Button label="Turn on" kind="outline" small busy={busy} disabled={busy || !pushKey} onPress={() => void turnOn()} />}
      />
    );
  if (state === "denied")
    return <Row icon="notification01" title="Notifications in this browser" detail="Blocked by the browser. Allow them for this site in its settings to turn them back on." />;
  if (appleTab())
    return <Row icon="notification01" title="Notifications in this browser" detail="Add Arakun to your home screen first: tap Share, then Add to Home Screen." />;
  return <Row icon="notification01" title="Notifications in this browser" detail="They need the HTTPS address (Tailscale). The local network cannot deliver them." />;
}

/**
 * Lets go of the computer this browser paired with on its own server: the
 * token dies there and here, with the push subscription, and pairing is next.
 */
export function Unpair() {
  const router = useRouter();
  const host = useLink((s) => s.host);
  const unpair = async () => {
    if (!confirm(`Unpair this browser from ${host || location.hostname}?\n\nYou will need a new code from Arakun to pair it again.`)) return;
    try {
      await api("/unpair", { method: "POST" });
    } catch {
      // The computer may be away; the token is dropped here regardless.
    }
    if ("serviceWorker" in navigator && window.isSecureContext) {
      try {
        const reg = await navigator.serviceWorker.ready;
        await (await reg.pushManager.getSubscription())?.unsubscribe();
      } catch {
        // Nothing to undo.
      }
    }
    const link = activeLink();
    setActiveLink(null);
    link?.close();
    forgetToken();
    setPairMessage("");
    setPaired(false);
    router.replace("/pair");
  };
  return <Row title="Unpair this browser" detail="You will need a new code from Arakun to pair it again." danger onPress={() => void unpair()} />;
}
