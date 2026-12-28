// public/sw.js: a push for the session a visible window is looking at
// shows no notification, at the new address (`#/s/<id>`) and the old one
// (`#s=<id>`). `npm test` runs it.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const here = dirname(fileURLToPath(import.meta.url));
const source = readFileSync(join(here, "..", "public", "sw.js"), "utf8");

/// The worker with `windows` open; gives back how many notifications a push
/// for `session` showed.
async function push(windows, session, extra = {}, all = false) {
  const on = {};
  const shown = [];
  const self = {
    addEventListener: (type, fn) => (on[type] = fn),
    skipWaiting() {},
    clients: { matchAll: async () => windows, claim: async () => {} },
    registration: { showNotification: async (title, opts) => shown.push({ title, opts }) },
  };
  vm.runInNewContext(source, { self }, { filename: "sw.js" });
  let done;
  on.push({ data: { json: () => ({ session, title: "t", body: "b", ...extra }) }, waitUntil: (p) => (done = p) });
  await done;
  return all ? shown : shown.length;
}

const win = (url, visibilityState = "visible") => ({ url, visibilityState });

test("no notification for the session a window shows at the new address", async () => {
  assert.equal(await push([win("https://h/#/s/abc")], "abc"), 0);
});

test("no notification for the session a window shows at the app's path", async () => {
  assert.equal(await push([win("https://h/s/abc")], "abc"), 0);
  assert.equal(await push([win("https://h/s/abc?sheet=changes")], "abc"), 0);
});

test("a notification when the app's path shows another session or screen", async () => {
  assert.equal(await push([win("https://h/s/abcd")], "abc"), 1);
  assert.equal(await push([win("https://h/settings")], "abc"), 1);
  assert.equal(await push([win("https://h/x/s/abc")], "abc"), 1);
});

test("no notification for the session a window shows at the old address", async () => {
  assert.equal(await push([win("https://h/#s=abc")], "abc"), 0);
});

test("no notification for the session a window shows under a sheet", async () => {
  assert.equal(await push([win("https://h/#/s/abc?sheet=changes")], "abc"), 0);
});

test("a notification when the window shows another screen", async () => {
  assert.equal(await push([win("https://h/#/inbox")], "abc"), 1);
});

test("a notification when the window shows another session that starts the same", async () => {
  assert.equal(await push([win("https://h/#/s/abcd")], "abc"), 1);
  assert.equal(await push([win("https://h/#s=abcd")], "abc"), 1);
});

test("a notification when the window is hidden", async () => {
  assert.equal(await push([win("https://h/#/s/abc", "hidden")], "abc"), 1);
});

test("the body starts with the environment and turn length on its own line", async () => {
  const [n] = await push([], "abc", { env: "app", secs: 252 }, true);
  assert.equal(n.opts.body, "app \u00b7 4m 12s\nb");
  const [short] = await push([], "abc", { env: "app", secs: 42 }, true);
  assert.equal(short.opts.body, "app \u00b7 42s\nb");
});

test("the environment alone, and no subtitle without one", async () => {
  const [a] = await push([], "abc", { env: "app" }, true);
  assert.equal(a.opts.body, "app\nb");
  const [b] = await push([], "abc", { secs: 90 }, true);
  assert.equal(b.opts.body, "b");
  const [old] = await push([], "abc", {}, true);
  assert.equal(old.opts.body, "b");
});

/// The worker as a browser that shows `maxActions` buttons, with `windows`
/// open. `answers` is what a page says back to a button. `opens` is the page
/// a tap opens; `readyFirst` has it say it is ready before `openWindow` returns.
function worker({ windows = [], maxActions = 2, answers = "done", opens = null, readyFirst = false, onOpen = () => {} } = {}) {
  const on = {};
  const shown = [];
  const handed = [];
  let opened = 0;
  const self = {
    addEventListener: (type, fn) => (on[type] = fn),
    skipWaiting() {},
    Notification: { maxActions },
    clients: {
      matchAll: async () => windows,
      claim: async () => {},
      openWindow: async (url) => {
        opened++;
        onOpen(url);
        if (opens && readyFirst) on.message({ data: { ready: true }, source: opens });
        return opens;
      },
    },
    registration: { showNotification: async (title, opts) => shown.push({ title, opts }) },
  };
  for (const w of opens ? [...windows, opens] : windows) {
    w.postMessage = (msg, [port]) => {
      handed.push(msg);
      port.postMessage({ outcome: answers });
    };
  }
  vm.runInNewContext(source, { self, MessageChannel, setTimeout, clearTimeout }, { filename: "sw.js" });
  return {
    shown,
    handed,
    opened: () => opened,
    async push(msg) {
      let done;
      on.push({ data: { json: () => msg }, waitUntil: (p) => (done = p) });
      await done;
      return shown[shown.length - 1];
    },
    async click(notification, action = "") {
      let done;
      on.notificationclick({ notification: { ...notification, close() {} }, action, waitUntil: (p) => (done = p) });
      await done;
      return shown[shown.length - 1];
    },
  };
}

const allowDeny = { call: "c1", permission: [{ option: "ok", name: "Allow", allow: true }, { option: "no", name: "Deny", allow: false }] };

test("a permission gets Allow and Deny where the browser shows two buttons", async () => {
  const w = worker();
  const n = await w.push({ kind: "input", session: "s1", title: "Fix", body: "Run: ls", reply: allowDeny });
  assert.deepEqual(n.opts.actions.map((a) => ({ ...a })), [
    { action: "0", title: "Allow" },
    { action: "1", title: "Deny" },
  ]);
  assert.equal(n.opts.data.call, "c1");
});

test("no buttons where the browser shows fewer than the choices", async () => {
  const none = await worker({ maxActions: 0 }).push({ kind: "input", session: "s1", reply: allowDeny });
  assert.equal(none.opts.actions.length, 0);
  const three = { call: "c2", choices: ["a", "b", "c"] };
  const two = await worker({ maxActions: 2 }).push({ kind: "input", session: "s1", reply: three });
  assert.equal(two.opts.actions.length, 0);
  const plain = await worker().push({ kind: "input", session: "s1" });
  assert.equal(plain.opts.actions.length, 0);
});

test("a button hands its answer to the open page and says how it went", async () => {
  const page = win("https://h/#/inbox", "hidden");
  const w = worker({ windows: [page] });
  const n = await w.push({ kind: "input", session: "s1", title: "Fix", body: "Run: ls", reply: allowDeny });
  const said = await w.click({ data: n.opts.data }, "1");
  assert.deepEqual({ ...w.handed[0].reply }, { session: "s1", call: "c1", title: "Deny", option: "no" });
  assert.equal(said.title, "Fix");
  assert.equal(said.opts.body, "Answered: Deny");
  assert.equal(said.opts.silent, true);
  assert.equal(said.opts.tag, "arakun-s1");
  assert.equal(w.opened(), 0);
});

test("a choice goes as the answer, and a late one says so", async () => {
  const w = worker({ windows: [win("https://h/")], answers: "answered" });
  const n = await w.push({ kind: "input", session: "s1", title: "Fix", reply: { call: "c2", choices: ["Yes", "No"] } });
  const said = await w.click({ data: n.opts.data }, "0");
  assert.equal(w.handed[0].reply.answer, "Yes");
  assert.equal(said.opts.body, "This was already answered.");
});

test("without a page, one that cannot open says the computer was not reached", async () => {
  const w = worker({ opens: null });
  const n = await w.push({ kind: "input", session: "s1", title: "Fix", reply: allowDeny });
  const said = await w.click({ data: n.opts.data }, "0");
  assert.equal(w.opened(), 1);
  assert.equal(said.opts.body, "Could not reach the computer. Open the session to answer.");
});

test("a page opened for a tap may say it is ready before the worker knows it", async () => {
  const page = { id: "p1", url: "https://h/#s=s1", visibilityState: "visible" };
  const w = worker({ opens: page, readyFirst: true });
  const n = await w.push({ kind: "input", session: "s1", title: "Fix", reply: allowDeny });
  const said = await w.click({ data: n.opts.data }, "0");
  assert.equal(w.opened(), 1);
  assert.equal(w.handed[0].reply.option, "ok");
  assert.equal(said.opts.body, "Answered: Allow");
});

test("a failed run has a notice of its own, which opens its automation", async () => {
  const urls = [];
  const w = worker({ onOpen: (url) => urls.push(url) });
  const failed = { kind: "error", automation: "7", computer: "abc", title: "Nightly tests", body: "Stopped at step 2: exit code 1" };
  const n = await w.push(failed);
  assert.equal(n.opts.tag, "arakun-automation-abc-7");
  await w.click({ data: n.opts.data });
  // A computer without a label on the relay sends none.
  const local = await w.push({ ...failed, computer: undefined });
  await w.click({ data: local.opts.data });
  assert.deepEqual(urls, ["/automations/7?on=abc", "/automations/7"]);

  const posted = [];
  const page = { focus() {}, visibilityState: "visible", url: "https://h/" };
  const open = worker({ windows: [page] });
  page.postMessage = (m) => posted.push({ ...m });
  await open.click({ data: n.opts.data });
  assert.deepEqual(posted, [{ automation: "7", computer: "abc" }]);
});

test("tapping the notice itself still opens the session", async () => {
  const w = worker();
  const n = await w.push({ kind: "input", session: "s1", title: "Fix", reply: allowDeny });
  const count = w.shown.length;
  await w.click({ data: n.opts.data });
  assert.equal(w.opened(), 1);
  assert.equal(w.shown.length, count);
});
