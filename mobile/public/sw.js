// The service worker: what lets the phone add the page to its home screen as an
// app, and what hears push messages while the page is closed. It caches
// nothing on purpose: the page comes from the computer right next to it, and
// a stale copy would be worse than no page while that computer is off.
"use strict";

self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (ev) => ev.waitUntil(self.clients.claim()));

// A notice from the computer: { kind, session, title, body, env?, secs?, reply? }. The computer
// already skips phones looking at that session; this covers the moment in
// between, when the page is open on it but the computer has not heard yet. One
// about a failed run has { automation, computer? } in place of the session.
self.addEventListener("push", (ev) => {
  let msg;
  try {
    msg = ev.data.json();
  } catch (e) {
    return;
  }
  ev.waitUntil(
    self.clients.matchAll({ type: "window", includeUncontrolled: true }).then((wins) => {
      const looking = wins.some((w) => w.visibilityState === "visible" && showing(w.url) === String(msg.session));
      if (looking) return;
      const buttons = replyButtons(msg.reply);
      return self.registration.showNotification(msg.title || "Arakun", {
        body: withSubtitle(subtitle(msg.env, msg.secs), msg.body || ""),
        icon: "icon-192.png",
        badge: "icon-192.png",
        // One notice per session or automation on the shade: a newer one replaces the older.
        tag: msg.session ? `arakun-${msg.session}` : `arakun-automation-${msg.computer || ""}-${msg.automation}`,
        renotify: true,
        actions: buttons.map((b, i) => ({ action: String(i), title: b.title })),
        data: { session: msg.session, automation: msg.automation, computer: msg.computer, title: msg.title || "Arakun", call: buttons.length ? msg.reply.call : "", buttons },
      });
    })
  );
});

// "app", or "app \u00b7 4m 12s" for a turn of a minute or more and "app \u00b7 42s"
// for a shorter one. Empty without an environment. The page has no subtitle
// line, so it goes first in the body.
function subtitle(env, secs) {
  if (typeof env !== "string" || !env) return "";
  if (typeof secs !== "number" || !isFinite(secs) || secs < 0) return env;
  const s = Math.floor(secs);
  return s >= 60 ? `${env} \u00b7 ${Math.floor(s / 60)}m ${s % 60}s` : `${env} \u00b7 ${s}s`;
}

function withSubtitle(sub, body) {
  return sub ? (body ? `${sub}\n${body}` : sub) : body;
}

// The session a window's address shows: the path `/s/<id>` of the Expo
// app, or the old page's `#/s/<id>` and `#s=<id>`. Whole ids only: `abc` is
// not `abcd`. A sheet open over the session adds `?sheet=…`, and the session
// is still on screen.
function showing(url) {
  const m = /^[a-z]+:\/\/[^/]+\/s\/([^/?#]+)(?:\?[^#]*)?(?:#.*)?$/.exec(url) || /#(?:\/s\/|s=)([^/?#]+)(?:\?[^#]*)?$/.exec(url);
  if (!m) return null;
  try {
    return decodeURIComponent(m[1]);
  } catch (e) {
    return null;
  }
}

// The buttons a notice gets from its `reply` (core/src/phone/notify.rs, `reply`):
// Allow and Deny for a permission, one per choice for a short question. Each
// holds what the page sends the computer. None where the browser shows fewer
// buttons than there are, or none at all (iOS): half the choices would mislead.
function replyButtons(reply) {
  if (!reply || typeof reply !== "object" || typeof reply.call !== "string" || !reply.call) return [];
  let buttons = [];
  if (Array.isArray(reply.permission)) {
    buttons = reply.permission
      .filter((p) => p && typeof p.option === "string" && typeof p.name === "string")
      .map((p) => ({ title: p.name, option: p.option }));
  } else if (Array.isArray(reply.choices)) {
    buttons = reply.choices.filter((c) => typeof c === "string" && c).map((c) => ({ title: c, answer: c }));
  }
  const max = (self.Notification && self.Notification.maxActions) || 0;
  return buttons.length && buttons.length <= max ? buttons : [];
}

/// How long a tap on a button waits for the page to answer through its link.
const REPLY_MS = 30_000;
/// Pages opened to answer a tap, waiting for them to say they are ready.
const opening = [];
/// Pages that said they are ready with nothing waiting yet, by client id, with
/// when: a page may say so before `openWindow` gives the worker its id.
const early = new Map();

// Tapping the notice opens that session or automation: in the page already open, or in a
// new one. Tapping one of its buttons answers without opening it.
self.addEventListener("notificationclick", (ev) => {
  ev.notification.close();
  const data = ev.notification.data || {};
  const session = data.session;
  const button = ev.action && Array.isArray(data.buttons) ? data.buttons[Number(ev.action)] : null;
  if (button && session && data.call) {
    ev.waitUntil(answer(data, button));
    return;
  }
  const automation = !session && data.automation;
  const on = automation && data.computer ? `?on=${encodeURIComponent(data.computer)}` : "";
  const target = session ? `/#s=${encodeURIComponent(session)}` : automation ? `/automations/${encodeURIComponent(automation)}${on}` : "/";
  ev.waitUntil(
    self.clients.matchAll({ type: "window", includeUncontrolled: true }).then((wins) => {
      const win = wins[0];
      if (win) {
        win.postMessage(automation ? { automation, computer: data.computer } : { open: session });
        return win.focus();
      }
      return self.clients.openWindow(target);
    })
  );
});

// The worker has no way to the computer of its own: the sealed link lives in
// the page. So a page answers, one already open even in the background, or
// else one opened for it. Then a quiet notice says how it went.
async function answer(data, button) {
  const reply = { session: data.session, call: data.call, title: button.title };
  if (button.option !== undefined) reply.option = button.option;
  else reply.answer = button.answer;
  let outcome;
  try {
    const wins = await self.clients.matchAll({ type: "window" });
    const win = wins[0] || (await opened(`/#s=${encodeURIComponent(data.session)}`));
    outcome = win ? await ask(win, reply) : "offline";
  } catch (e) {
    outcome = "offline";
  }
  return self.registration.showNotification(data.title || "Arakun", {
    body: said(outcome, button.title),
    icon: "icon-192.png",
    badge: "icon-192.png",
    tag: `arakun-${data.session}`,
    silent: true,
    data: { session: data.session },
  });
}

// What the quiet notice says.
function said(outcome, title) {
  if (outcome === "done") return `Answered: ${title}`;
  if (outcome === "answered") return "This was already answered.";
  return "Could not reach the computer. Open the session to answer.";
}

// A page opened for a tap, once it says it is ready (`{ready: true}`), or null.
async function opened(url) {
  const win = await self.clients.openWindow(url);
  if (!win) return null;
  const said = early.get(win.id);
  if (said) {
    early.delete(win.id);
    return said.client;
  }
  return new Promise((resolve) => {
    const wait = { id: win.id };
    const timer = setTimeout(() => wait.resolve(null), REPLY_MS);
    wait.resolve = (ready) => {
      clearTimeout(timer);
      const at = opening.indexOf(wait);
      if (at >= 0) opening.splice(at, 1);
      resolve(ready);
    };
    opening.push(wait);
  });
}

self.addEventListener("message", (ev) => {
  if (!ev.data || !ev.data.ready || !ev.source) return;
  const waits = opening.filter((w) => w.id === ev.source.id);
  for (const wait of waits) wait.resolve(ev.source);
  if (waits.length) return;
  // Every page says it is ready when it loads; keep only the recent ones.
  const now = Date.now();
  for (const [id, said] of early) if (now - said.at > REPLY_MS) early.delete(id);
  early.set(ev.source.id, { client: ev.source, at: now });
});

// Hands the answer to page `win` and waits for its outcome: "done",
// "answered" or "offline".
function ask(win, reply) {
  return new Promise((resolve) => {
    const channel = new MessageChannel();
    const done = (o) => {
      clearTimeout(timer);
      channel.port1.close();
      resolve(o === "done" || o === "answered" ? o : "offline");
    };
    const timer = setTimeout(() => done("offline"), REPLY_MS);
    channel.port1.onmessage = (ev) => done(ev.data && ev.data.outcome);
    win.postMessage({ reply }, [channel.port2]);
  });
}
