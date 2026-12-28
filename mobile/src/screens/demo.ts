// A link that holds its state here, with no computer behind it: made-up
// sessions for development builds until sign-in and pairing give the app a
// real one, and the link the screen tests set.

import { sentAutomation, type AutomationAsked, type AutomationRow, type AutomationRun } from "../lib/automations";
import type { Link } from "../lib/link";
import { closeSession, emptyLink, openSession, watchSubagent, type Entry, type InboxSession, type LinkEvent, type LinkState, type Place } from "../lib/model";

export type HeldLink = Link & {
  /** What the screens sent, in order. */
  sent: unknown[];
  /** Changes the state as a message from the computer would. */
  set(over: Partial<LinkState>): void;
  /** Says what the screens must act on, as the computer's messages do. */
  emit(e: LinkEvent): void;
};

export function heldLink(over: Partial<LinkState> = {}): HeldLink {
  let state: LinkState = { ...emptyLink(), connected: true, ...over };
  const sent: unknown[] = [];
  const listeners = new Set<() => void>();
  const heard = new Set<(e: LinkEvent) => void>();
  const put = (next: LinkState) => {
    state = next;
    for (const fn of listeners) fn();
  };
  return {
    sent,
    subscribe(fn) {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    subscribeEvents(fn) {
      heard.add(fn);
      return () => heard.delete(fn);
    },
    getState: () => state,
    // As the real link: `open` and `close` change the session in the state too.
    send(m) {
      sent.push(m);
      const msg = m as { type: string; session?: unknown; subagent?: unknown };
      if (msg.type === "open" && typeof msg.session === "string") put(openSession(state, msg.session));
      else if (msg.type === "close") put(closeSession(state));
      else if (msg.type.startsWith("automation")) put(sentAutomation(state, m as { type: string }));
      else if (msg.type === "subagent") put(watchSubagent(state, typeof msg.subagent === "string" ? msg.subagent : null));
    },
    fetch: () => Promise.reject(new Error("no computer behind a held link")),
    reconnectNow() {},
    retryNow() {},
    wake() {},
    watchNotice() {},
    setMe(patch) {
      put({ ...state, me: { ...state.me, ...patch } as LinkState["me"] });
    },
    close() {},
    set(o) {
      put({ ...state, ...o });
    },
    emit(e) {
      for (const fn of heard) fn(e);
    },
  };
}

/** The phone page's demo sessions (phone/src/demo.tsx), as the computer "studio" would list them. */
export function demoLink(): HeldLink {
  const now = Math.floor(Date.now() / 1000);
  const inbox: InboxSession[] = [
    { id: "a", title: "Fix the relay reconnect", agent: "claude", status: "needs_input", project: "arakun", env: "env/brave-otter", updated: now - 60, added: 38, removed: 9, asks: { kind: "permission", text: "cargo test --locked relay", call: "p1" } },
    { id: "b", title: "Pairing code expiry", agent: "codex", status: "error", project: "arakun", env: "feat/pair-expiry", updated: now - 240 },
    { id: "c", title: "Phone tab empty state", agent: "claude", status: "working", project: "arakun", env: "env/quiet-heron", updated: now - 5, added: 24, removed: 6 },
    { id: "d", title: "Deploy the relay worker", agent: "droid", status: "working", project: "relay", env: "main", updated: now - 20 },
    { id: "e", title: "Windows ISO build", agent: "codex", status: "idle", project: "iso", env: "main", updated: now - 3600, added: 3, removed: 1 },
    // A swarm: a captain and the workers it started, one of which asks.
    { id: "f", title: "Rate limit POST /shorten", agent: "claude", status: "working", project: "shortener", env: "main", updated: now - 30, captain: true },
    { id: "f1", title: "Sliding window counter", agent: "claude", status: "working", project: "shortener", env: "env/calm-finch", updated: now - 12, added: 41, removed: 3, opener: "f" },
    { id: "f2", title: "Limiter tests", agent: "claude", status: "needs_input", project: "shortener", env: "env/keen-lark", updated: now - 45, opener: "f", asks: { kind: "permission", text: "npm test -- --watch=false", call: "p2" } },
    { id: "f3", title: "Docs for the limit", agent: "codex", status: "idle", project: "shortener", env: "env/mild-wren", updated: now - 300, added: 18, opener: "f" },
    { id: "g", title: "Tidy up the release checks", agent: "claude", status: "needs_input", project: "arakun", env: "main", updated: now - 90, asks: { kind: "automation", text: `${DEMO_ASKED.title}: ${DEMO_ASKED.name}`, call: "p3" } },
  ] as InboxSession[];
  const places: Place[] = [
    { path: "/w/arakun", project: "arakun", env: "arakun", agent: "claude" },
    { path: "/w/arakun-otter", project: "arakun", env: "env/brave-otter", branch: "env/brave-otter", agent: "claude" },
    { path: "/w/relay", project: "relay", env: "relay", agent: "droid" },
    { path: "/w/iso", project: "iso", env: "iso", agent: "codex" },
    { path: "/w/shortener", project: "shortener", env: "shortener", agent: "claude" },
  ];
  const link = heldLink({ host: "studio", inbox, places });
  // An opened session comes at once, with a short made-up turn.
  const send = link.send;
  link.send = (m) => {
    send(m);
    const s = link.getState().session;
    if (m.type === "open" && s) {
      const asks = link.getState().inbox.find((r) => r.id === s.id)?.asks;
      const automation = asks?.kind === "automation" ? { automation: DEMO_ASKED, options: DEMO_ALLOW } : {};
      const permission = asks?.call ? { tool_call_id: asks.call, title: asks.text, options: DEMO_OPTIONS, ...automation } : null;
      link.set({ session: { ...s, loaded: true, count: DEMO_TURN.length, entries: DEMO_TURN, permission, changes: { files: 3, added: 38, removed: 9 } } });
    }
    if (m.type === "changes") link.set({ changes: DEMO_CHANGES });
    if (m.type === "diff") link.set({ diffs: { ...link.getState().diffs, [`${m.entry}:${m.index}`]: DEMO_DIFF } as unknown as LinkState["diffs"] });
    // An answer is taken at once: the session goes on working.
    if (m.type === "permission") {
      const inbox = link.getState().inbox.map((r): InboxSession => (r.id === m.session ? { ...r, status: "working", asks: undefined } : r));
      const open = link.getState().session;
      link.set({ inbox, session: open && open.id === m.session ? { ...open, permission: null } : open });
    }
    if (m.type === "usage") link.set({ usage: { type: "usage", agents: demoUsage(now) } });
    if (m.type === "automations" && !link.getState().automations) link.set({ automations: { list: demoAutomations(now) } });
    const list = link.getState().automations?.list ?? [];
    if (m.type === "automation") link.set({ automation: { id: Number(m.id), runs: demoRuns(now, list.find((a) => a.id === m.id)?.last ?? null) } });
    if (m.type === "automation_run") {
      const run: AutomationRun = { id: Math.floor(Date.now() / 1000), state: "running", at: Math.floor(Date.now() / 1000), cause: "by_hand" };
      const open = link.getState().automation;
      link.set({
        automations: { list: list.map((a) => (a.id === m.id ? { ...a, last: run } : a)) },
        automation: open && open.id === m.id ? { ...open, runs: [run, ...(open.runs ?? [])] } : open,
      });
      link.emit({ type: "ran", id: Number(m.id), run });
    }
  };
  return link;
}

const DEMO_OPTIONS = [
  { id: "allow", name: "Allow", kind: "allow_once" },
  { id: "always", name: "Always allow", kind: "allow_always" },
  { id: "deny", name: "Deny", kind: "reject_once" },
];

const DEMO_ALLOW = [
  { id: "allow", name: "Allow", kind: "allow_once" },
  { id: "decline", name: "Don't allow", kind: "reject_once" },
];

const DEMO_ASKED: AutomationAsked = {
  title: "Claude Code wants to add an automation",
  name: "Fix failing checks",
  lines: [
    { word: "WHEN", text: "Checks fail on a pull request of yours" },
    {
      word: "DO",
      text: `Ask Claude Code: Read the log of the failed check and find the first error, not the last one.

Reproduce it here with the same command the check ran. If it passes here, run it five more times: a test that fails sometimes is the bug, so fix the test and don't retry the check.

Fix the cause. Don't skip a test, don't raise a timeout, and don't touch files the pull request doesn't change unless the error is in them.

Run the checks again, commit with a message that names the cause, and push to the pull request's branch. Comment on the pull request with what failed and why, in two sentences.`,
    },
    { word: "THEN", text: "Run make check" },
  ],
  facts: [
    { label: "Runs in", value: "arakun · the pull request's environment" },
    { label: "Permissions", value: "Accept edits" },
    { label: "Repeats", value: "Every time, until you turn it off" },
  ],
  note: "It starts by itself from then on. You find it in Automations.",
};

const DEMO_CHANGES = [
  {
    text: "The relay drops the phone after a laptop sleeps. Find out why.",
    files: [
      { name: "socket.rs", path: "relay/src/socket.rs", diffs: [[2, 0]], added: 27, removed: 4 },
      { name: "ping.rs", path: "relay/src/ping.rs", diffs: [[2, 1]], added: 9, removed: 2 },
      { name: "relay.toml", path: "relay/relay.toml", diffs: [[2, 2]], added: 2, removed: 3 },
    ],
  },
];

const DEMO_DIFF = {
  path: "relay/src/socket.rs",
  added: 6,
  removed: 1,
  lines: [
    "@@ -41,5 +41,10 @@",
    [" ", 41, "async fn pump(mut ws: Socket) {"],
    ["-", 42, "    while let Some(m) = ws.next().await {"],
    ["+", 42, "    let mut tick = interval(PING_EVERY);"],
    ["+", 43, "    let mut heard = Instant::now();"],
    ["+", 44, "    loop {"],
    ["+", 45, "        if heard.elapsed() > LIMIT {"],
    ["+", 46, "            return ws.close().await;"],
    ["+", 47, "        }"],
    [" ", 48, "        handle(m);"],
  ],
};

const DEMO_TURN: Entry[] = [
  { type: "user", text: "The relay drops the phone after a laptop sleeps. Find out why.", elapsed_ms: 94_000 },
  { type: "thought", text: "The socket may stay half open after a sleep, so no close event fires." },
  { type: "tool", title: "Read relay/src/socket.rs", status: "completed", locations: ["relay/src/socket.rs"] },
  { type: "tool", title: "cargo test", command: "cargo test --locked relay", status: "completed", output: "test result: ok. 42 passed" },
  { type: "plan", entries: [{ status: "completed", content: "Find where the ping stops" }, { status: "in_progress", content: "Reconnect when a pong is late" }] },
  { type: "agent", text: "The socket stays **half open** after the laptop sleeps: no close event comes, so the phone waits on a dead link. A ping every 15 s with a 40 s limit fixes it." },
];

/** Automations in each state a row can have. */
function demoAutomations(now: number): AutomationRow[] {
  const row = { project: "arakun", computer: "studio", on: true, by_hand: false, needs_pull: false };
  return [
    { ...row, id: 1, name: "Fix failing checks", trigger: "When checks fail on a pull request of yours", needs_pull: true, last: { id: 12, state: "waiting", at: now - 300, cause: "event", event: "#12: checks failed", session: "a" } },
    { ...row, id: 2, name: "Find critical bugs", trigger: "Weekdays at 09:00", last: { id: 11, state: "running", at: now - 240, cause: "schedule", session: "c" } },
    { ...row, id: 3, name: "Run the tests", trigger: "By hand", by_hand: true, last: { id: 10, state: "done", at: now - 7_500, ended: now - 7_200, cause: "by_hand" } },
    { ...row, id: 4, name: "Deploy the relay", trigger: "When main gets new commits", project: "relay", last: { id: 9, state: "failed", at: now - 3_700, ended: now - 3_600, cause: "event", event: "New commits on main", why: "Stopped at step 2: exit code 1" } },
    { ...row, id: 5, name: "Weekly changelog", trigger: "Fridays at 16:00", project: "relay", on: false, last: null },
    { ...row, id: 6, name: "Merge when green", trigger: "When checks pass on #64", project: "storefront", merges: 64, needs_github: true, last: null },
    { ...row, id: 7, name: "Poll the queue", trigger: "Every minute", project: "storefront", never: "Every 5 minutes is the most often", last: null },
  ];
}

function demoRuns(now: number, last: AutomationRun | null): AutomationRun[] {
  if (!last) return [];
  return [
    last,
    { id: 3, state: "skipped", at: now - 90_000, ended: now - 90_000, cause: "schedule", why: "The last run was still going" },
    { id: 2, state: "failed", at: now - 180_000, ended: now - 179_940, cause: "by_hand", why: "Stopped at step 2: exit code 1" },
    { id: 1, state: "done", at: now - 270_000, ended: now - 268_860, cause: "schedule", session: "e" },
  ];
}

/** Two agents' plan limits, as the computer would send them. */
function demoUsage(now: number): unknown[] {
  return [
    {
      agent: "claude",
      name: "Claude Code",
      plan: "Max",
      signed_in: true,
      rows: [
        { label: "5-hour limit", percent: 32, detail: "resets in 2h" },
        { label: "Weekly limit", percent: 74, detail: "resets Mon" },
      ],
      at: now - 30,
    },
    { agent: "codex", name: "Codex", plan: "Plus", signed_in: true, rows: [{ label: "Weekly limit", percent: 18, detail: "resets Thu" }], at: now - 30 },
  ];
}
