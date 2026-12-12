// SPDX-License-Identifier: AGPL-3.0-only
// What a host (the Artifacts tab, `arakun artifact check`, a share server's
// thumbnailer) reads from the page: `ready`, `capture`, `errors`, `kind`.
// The host calls in; nothing here calls out, so a page works anywhere.

import { loadFonts } from "./fonts.js";

/** Messages of what failed, oldest first. */
export const errors = [];

let resolveReady;
/** Resolves once fonts are loaded and the first frame is drawn. */
export const ready = new Promise((resolve) => {
  resolveReady = resolve;
});

let artifact = null;
let panel = null;

export function markReady() {
  resolveReady();
}

/** The artifact on the page: `"scene"`, later `"diagram"` and so on. */
export function kind() {
  return artifact?.kind ?? null;
}

/**
 * An artifact kind registers what the host hooks do for it.
 * @param {{ kind: string, capture: (options: object) => Promise<string> }} a
 */
export function register(a) {
  artifact = a;
}

/**
 * A PNG `data:` URL of the artifact without its controls. The same
 * arguments give the same picture.
 */
export function capture(options = {}) {
  if (!artifact) return Promise.reject(new Error("this page has no artifact to capture"));
  return ready.then(() => artifact.capture(options));
}

/**
 * Records a failure and shows it in the page. A message that repeats (a
 * frame that throws sixty times a second) is recorded once.
 */
export function reportError(error, where = "") {
  const text = (where ? `${where}: ` : "") + describe(error);
  if (errors[errors.length - 1] !== text) errors.push(text);
  showPanel(text);
}

/** Hides the panel once the page draws again. `errors` keeps its history. */
export function clearError() {
  if (panel) panel.hidden = true;
}

function describe(error) {
  if (error instanceof Error) {
    // The first stack line inside the page says where; the rest is the kit.
    // [ \t]*, not \s*: \s also matches \n, and a run of blank lines then backtracks.
    const at = /\n[ \t]*at (?:.*?\()?(?:[^()\s]*\/)?([^()\s/]+:\d+:\d+)\)?/.exec(error.stack ?? "");
    return at && !at[1].startsWith("kit.js") ? `${error.message} (${at[1]})` : error.message;
  }
  return String(error);
}

function showPanel(text) {
  if (!globalThis.document?.body) return;
  if (!panel) {
    panel = document.createElement("div");
    panel.setAttribute("role", "alert");
    panel.style.cssText =
      "position:fixed;left:16px;top:16px;max-width:min(560px,calc(100vw - 32px));z-index:2147483646;" +
      "padding:12px 14px;border-radius:8px;border:1px solid #f85149;background:var(--ground,#10121c);" +
      'color:var(--ink,#e6e8ef);font:12px/1.5 "Geist Mono",ui-monospace,monospace;white-space:pre-wrap;' +
      "overflow-wrap:anywhere;box-shadow:0 8px 24px rgb(0 0 0 / .25)";
    const title = document.createElement("div");
    title.textContent = "This artifact has an error";
    title.style.cssText = 'font:500 12px/1.5 "Geist",system-ui,sans-serif;color:#f85149;margin-bottom:4px';
    const body = document.createElement("div");
    panel.append(title, body);
    document.body.append(panel);
  }
  panel.lastChild.textContent = text;
  panel.hidden = false;
}

if (globalThis.addEventListener) {
  addEventListener("error", (e) => reportError(e.error ?? e.message));
  addEventListener("unhandledrejection", (e) => reportError(e.reason));
  // A page that loads the kit and makes nothing with it is still ready.
  addEventListener("load", () => {
    if (!artifact) loadFonts().then(markReady);
  });
}
