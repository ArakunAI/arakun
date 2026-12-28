import { emptyLink, type Entry, type InboxSession, type LinkState, type Session } from "../lib/model";
import snapshotFixture from "../../test/watch/snapshot.json";
import sessionFixture from "../../test/watch/session.json";
import commandsFixture from "../../test/watch/commands.json";
import approval from "../../test/automations/approval.json";
import signedOutFixture from "../../test/watch/signed-out.json";
import snapshotFullFixture from "../../test/watch/snapshot-full.json";
import snapshotOldFixture from "../../test/watch/snapshot-old.json";
import { MAX_TEXT, plainText, readCommand, snapshot, watchSession, widgetKey, widgetSnapshot } from "./format";

const AT = 1765900000;

const inbox: InboxSession[] = [
  { id: "s3", status: "idle", updated: 1765890000 },
  { id: "s1", title: "Write the release notes", project: "web", status: "working", updated: 1765899500 },
  { id: "s4", title: "Bump the parser", project: "core", status: "error", updated: 1765899000 },
  { id: "s2", title: "Fix the login redirect", project: "web", status: "needs_input", updated: 1765899990, asks: { kind: "permission", text: "npm test", call: "t1" } },
];

const live = (patch: Partial<LinkState> = {}): LinkState => ({ ...emptyLink(), connected: true, host: "studio", inbox, ...patch });

describe("snapshot", () => {
  it("lists what waits on you first, then what runs, then the rest, as the fixture says", () => {
    expect(snapshot(live(), "studio", AT)).toEqual(snapshotFixture);
  });

  it("is empty with no computer once the phone signs out, which erases the watch", () => {
    expect(snapshot(null, null, AT)).toEqual(signedOutFixture);
  });

  it("says offline while the computer is away", () => {
    expect(snapshot(live({ pcOffline: AT - 60 }), "studio", AT).online).toBe(false);
    expect(snapshot(live({ connected: false }), "studio", AT).online).toBe(false);
  });

  it("carries at most 30 sessions, keeping the waiting ones", () => {
    const many: InboxSession[] = Array.from({ length: 40 }, (_, i) => ({ id: `w${i}`, status: "working", updated: i }));
    const rows = snapshot(live({ inbox: [...many, { id: "late", status: "needs_input", updated: 0 }] }), "studio", AT).sessions;
    expect(rows).toHaveLength(30);
    expect(rows[0].id).toBe("late");
    expect(rows[1].id).toBe("w39");
  });
});

const open = (patch: Partial<Session> = {}): Session => ({
  id: "s1",
  title: "Fix the login redirect",
  agent: "claude",
  status: "needs_input",
  count: 43,
  from: 40,
  entries: [
    { type: "user", text: "Run the tests" },
    { type: "agent", text: "Running them **now**. The fix is in `login.ts`." },
    { type: "tool", id: "t1", command: "npm test", status: "pending" },
  ],
  permission: { tool_call_id: "t1", title: "Bash: npm test", options: [{ id: "yes", name: "Allow", kind: "allow_once" }, { id: "no", name: "Deny", kind: "reject_once" }] },
  question: null,
  place: "web",
  ...patch,
});

describe("watchSession", () => {
  it("gives the open session's entries as plain text and its permission's buttons, as the fixture says", () => {
    expect(watchSession(live({ session: open() }))).toEqual(sessionFixture);
  });
});

describe("watchSession asks", () => {
  const q = (questions: unknown[]) => live({ session: open({ permission: null, question: { tool_call_id: "q1", questions } }) });

  it("gives a question's options as buttons whose id is the answer", () => {
    expect(watchSession(q([{ question: "Which database?", options: ["staging", "prod"] }]))?.ask).toEqual({
      kind: "question",
      call: "q1",
      text: "Which database?",
      options: [
        { id: "staging", label: "staging" },
        { id: "prod", label: "prod" },
      ],
    });
  });

  it("takes words for a question without options", () => {
    expect(watchSession(q([{ question: "What should the branch be called?", options: [] }]))?.ask).toEqual({ kind: "reply", call: "q1", text: "What should the branch be called?" });
  });

  it("sends more than one question, or one with several picks, to the phone", () => {
    expect(watchSession(q([{ question: "A?", options: ["x"] }, { question: "B?", options: ["y"] }]))?.ask?.kind).toBe("phone");
    expect(watchSession(q([{ question: "A?", options: ["x", "y"], multi: true }]))?.ask?.kind).toBe("phone");
  });

  it("names a secret and sends it to the phone, without its fields", () => {
    const secret = { id: 7, label: "Stripe key", reason: "To test payments", fields: [{ name: "key", label: "Key" }], private: true };
    const out = watchSession(live({ session: open({ permission: null, secret }) }));
    expect(out?.ask).toEqual({ kind: "phone", text: "Asks for: Stripe key" });
    expect(JSON.stringify(out)).not.toContain("To test payments");
  });

  it("names an automation and sends it to the phone, without its prompt", () => {
    const permission = { tool_call_id: "p9", title: "PROMPT in full", options: [{ id: "y", name: "Allow", kind: "allow_once" }], automation: approval };
    const out = watchSession(live({ session: open({ permission }) }));
    expect(out?.ask).toEqual({ kind: "phone", call: "p9", text: "Claude Code wants to add an automation: Fix failing checks" });
    expect(JSON.stringify(out)).not.toMatch(/PROMPT|Read the log/);
    const row = { id: "g", title: "Tidy", agent: "claude", status: "needs_input" as const, asks: { kind: "automation", text: "Claude Code wants to add an automation: Fix failing checks", call: "p9" } };
    const listed = snapshot(live({ inbox: [row] }), "studio", 0).sessions[0];
    expect(listed).toMatchObject({ asks: row.asks.text });
    expect(listed).not.toHaveProperty("call");
  });

  it("has no ask when nothing waits", () => {
    expect(watchSession(live({ session: open({ permission: null, status: "working" }) }))).not.toHaveProperty("ask");
  });
});

describe("watchSession entries", () => {
  it("keeps the last 30 entries, numbered as in the session", () => {
    const entries: Entry[] = Array.from({ length: 50 }, (_, i) => ({ type: "agent", text: `line ${i}` }));
    const out = watchSession(live({ session: open({ from: 100, entries }) }));
    expect(out?.entries).toHaveLength(30);
    expect(out?.entries[0]).toEqual({ n: 120, kind: "agent", text: "line 20" });
  });

  it("cuts long words to 2,000 characters", () => {
    const out = watchSession(live({ session: open({ entries: [{ type: "agent", text: "a".repeat(5000) }] }) }));
    expect(out?.entries[0].text).toHaveLength(MAX_TEXT);
    expect(out?.entries[0].text.endsWith("…")).toBe(true);
  });

  it("leaves out entries the watch has no row for", () => {
    const out = watchSession(live({ session: open({ entries: [{ type: "compacted", before: 90, after: 20 }, { type: "user", text: "hi" }] }) }));
    expect(out?.entries).toEqual([{ n: 41, kind: "user", text: "hi" }]);
  });
});

describe("plainText", () => {
  it("drops Markdown's marks and keeps the words", () => {
    expect(plainText("# Done\n\nThe **fix** is in [login.ts](src/login.ts).\n\n```ts\nconst a = 1;\n```\n![shot](a.png)")).toBe("Done\n\nThe fix is in login.ts.\n\nconst a = 1;");
  });
});

describe("readCommand", () => {
  it("reads every command in the fixture as it is", () => {
    for (const c of commandsFixture) expect(readCommand(c)).toEqual(c);
  });

  it("says a watch from another version needs an update", () => {
    expect(readCommand({ v: 2, do: "list" })).toBe("update");
  });

  it("refuses what is not a command", () => {
    for (const bad of [null, "list", { v: 1 }, { v: 1, do: "delete", id: "s1" }, { v: 1, do: "open" }, { v: 1, do: "send", id: "s1" }, { v: 1, do: "send", id: "s1", text: "  " }, { v: 1, do: "answer", id: "s1", call: "t1" }, { v: 1, do: "answer", id: "s1", call: "t1", option: "a", text: "b" }]) {
      expect(readCommand(bad)).toBeNull();
    }
  });
});

describe("what the watch app gets on top of the list", () => {
  const places = [
    { path: "/w/web", project: "web", env: "web", branch: "main" },
    { path: "/w/core", project: "core" },
    { path: "/w/web-fix-login", project: "web", env: "fix-login" },
  ];
  const computers = [
    { label: "studio-7f3a", name: "studio", online: true },
    { label: "macbook-22c1", name: "macbook", online: false },
  ];

  it("names the picked computer, where a session can start and the account's computers, as the fixture says", () => {
    expect(snapshot(live({ places }), "studio", AT, { label: "studio-7f3a", computers })).toEqual(snapshotFullFixture);
  });

  it("names the permission a row waits on, and nothing for a question or a failed run", () => {
    const rows = snapshot(live({ inbox: [...inbox, { id: "s5", status: "needs_input", updated: 1, asks: { kind: "question", text: "Which?", call: "q1" } }] }), "studio", AT).sessions;
    expect(rows.filter((r) => r.call).map((r) => r.id)).toEqual(["s2"]);
  });

  it("carries at most 12 places and 12 computers", () => {
    const many = Array.from({ length: 20 }, (_, i) => ({ path: `/w/${i}`, project: `p${i}` }));
    const lots = Array.from({ length: 20 }, (_, i) => ({ label: `c${i}`, name: `c${i}`, online: true }));
    const out = snapshot(live({ places: many }), "studio", AT, { computers: lots });
    expect(out.places).toHaveLength(12);
    expect(out.computers).toHaveLength(12);
  });

  it("gives the widgets the list alone", () => {
    expect(widgetSnapshot(live({ places }), "studio", AT)).toEqual(snapshotFixture);
  });

  it("leaves an archived session out, as the phone's list does", () => {
    const state = live({ inbox: [...inbox, { id: "old", status: "error", updated: AT, settled: true }] });
    expect(widgetSnapshot(state, "studio", AT).sessions.map((s) => s.id)).not.toContain("old");
  });

  it("still reads as the snapshot an older watch knows, with fields added", () => {
    const { call: _call, ...first } = snapshotFixture.sessions[0];
    expect({ ...snapshotFixture, sessions: [first, ...snapshotFixture.sessions.slice(1)] }).toEqual(snapshotOldFixture);
  });
});

describe("widgetKey", () => {
  it("changes with what a widget shows, and not with the list's time or a row further down", () => {
    const a = snapshot(live(), "studio", AT);
    expect(widgetKey(snapshot(live(), "studio", AT + 600))).toBe(widgetKey(a));
    const renamed = inbox.map((s) => (s.id === "s3" ? { ...s, title: "Renamed" } : s));
    expect(widgetKey(snapshot(live({ inbox: renamed }), "studio", AT))).toBe(widgetKey(a));
    const answered = inbox.map((s) => (s.id === "s2" ? { ...s, status: "working" as const, asks: undefined } : s));
    expect(widgetKey(snapshot(live({ inbox: answered }), "studio", AT))).not.toBe(widgetKey(a));
    expect(widgetKey(snapshot(null, null, AT))).not.toBe(widgetKey(a));
  });
});

describe("the new commands", () => {
  it("refuses a start without a place or words, a pick without a label and an answer with two answers", () => {
    for (const bad of [
      { v: 1, do: "start", env: "/w/web" },
      { v: 1, do: "start", text: "hi" },
      { v: 1, do: "pick" },
      { v: 1, do: "answer", id: "s1", call: "t1", choice: "always" },
      { v: 1, do: "answer", id: "s1", call: "t1", choice: "allow", option: "yes" },
    ]) {
      expect(readCommand(bad)).toBeNull();
    }
  });
});
