// Notices on the page, through its service worker (public/sw.js) and the
// browser's push service: a tap opens its session or automation, a button on a notice is
// answered here, and a computer that lost this browser's subscription gets it
// again while the browser still allows notices.
import { useRouter } from "expo-router";
import { useEffect, useRef } from "react";

import { automationRoute } from "../lib/automations";
import type { Link } from "../lib/link";
import { notifyState, subscribePush } from "../lib/push";
import { answerForWorker } from "../lib/reply";

// The worker lets the page go on the home screen and hears pushes. Both need a
// secure origin; over plain http on the network there is neither.
if (typeof window !== "undefined" && window.isSecureContext && "serviceWorker" in navigator) {
  navigator.serviceWorker.register("/sw.js").catch(() => {});
}

export function usePush(link: Link | null): void {
  const router = useRouter();
  const current = useRef(link);
  useEffect(() => {
    current.current = link;
  }, [link]);

  useEffect(() => {
    const sw = "serviceWorker" in navigator ? navigator.serviceWorker : null;
    if (!sw) return;
    const onMessage = (ev: MessageEvent) => {
      // A tap on a notice while the page is open. It may be another computer's: the link says so if it is.
      if (ev.data?.open) {
        const id = String(ev.data.open);
        current.current?.watchNotice(id);
        router.push({ pathname: "/s/[session]", params: { session: id } });
      }
      if (ev.data?.automation) router.push(automationRoute(String(ev.data.automation), ev.data.computer ? String(ev.data.computer) : undefined));
      // A button on a notice: answered here, without changing the screen.
      if (ev.data?.reply) void answerForWorker(ev.data.reply, ev.ports[0]);
    };
    sw.addEventListener("message", onMessage);
    // A page the worker opened to answer a button waits for this.
    sw.controller?.postMessage({ ready: true });
    return () => sw.removeEventListener("message", onMessage);
  }, [router]);

  // After a new pairing, or on a computer opened for the first time, the
  // computer does not know this browser: subscribe again, so notices do not
  // stay silent until the person turns them off and on.
  useEffect(() => {
    if (!link) return;
    let done: unknown = null;
    const look = () => {
      const { me, pushKey } = link.getState();
      if (!me || me.notifying || !pushKey || done === me || notifyState() !== "on") return;
      done = me;
      subscribePush(pushKey).catch(() => {});
    };
    look();
    return link.subscribe(look);
  }, [link]);
}
