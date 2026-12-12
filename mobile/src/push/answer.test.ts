import type { Computer } from "../account/picked";
import type { Link } from "../lib/link";
import { emptyLink, type LinkEvent, type LinkState } from "../lib/model";
import { answerFromNotice, FIND_MS, keepsButtons, sentence, type AnswerDeps } from "./answer";
import { readAsk } from "./notice";

/** A link to a computer that lists `sessions` once it opens, and answers as `reply` says. */
function fakeLink(sessions: string[], reply: (msg: Record<string, unknown>) => LinkEvent | null) {
  let state: LinkState = emptyLink();
  const fns = new Set<() => void>();
  const events = new Set<(e: LinkEvent) => void>();
  const sent: Record<string, unknown>[] = [];
  let closed = false;
  const link = {
    subscribe: (fn: () => void) => (fns.add(fn), () => fns.delete(fn)),
    subscribeEvents: (fn: (e: LinkEvent) => void) => (events.add(fn), () => events.delete(fn)),
    getState: () => state,
    send(msg: Record<string, unknown>) {
      sent.push(msg);
      const e = reply(msg);
      if (e) queueMicrotask(() => events.forEach((fn) => fn(e)));
    },
    close: () => {
      closed = true;
    },
  } as unknown as Link;
  const open = () => {
    state = { ...state, host: "mac", inbox: sessions.map((id) => ({ id }) as LinkState["inbox"][number]) };
    fns.forEach((fn) => fn());
  };
  return { link, open, sent, closed: () => closed };
}

const computer = (label: string, online = true): Computer => ({ label, name: label.toUpperCase(), pub: "k", online });
const ask = readAsk({ type: "question", tool_call_id: "t1", choices: ["yes", "no"] })!;

describe("answering from a notice", () => {
  beforeEach(() => jest.useFakeTimers({ doNotFake: ["queueMicrotask"] }));
  afterEach(() => jest.useRealTimers());

  it("sends the answer only to the computer that has the session, the one picked last first", async () => {
    const a = fakeLink(["s9"], () => null);
    const b = fakeLink(["s1"], () => ({ type: "answered", id: "s1", tool_call_id: "t1", ok: true }));
    const opened: string[] = [];
    const deps: AnswerDeps = {
      computers: async () => [computer("b"), computer("off", false), computer("a")],
      last: () => "a",
      open: (c) => {
        opened.push(c.label);
        const f = c.label === "a" ? a : b;
        queueMicrotask(f.open);
        return f.link;
      },
    };
    const outcome = await answerFromNotice({ session: "s1", ask, action: "choice:0" }, deps);
    expect(outcome).toEqual({ k: "answered" });
    expect(opened).toEqual(["a", "b"]);
    expect(a.sent).toEqual([]);
    expect(b.sent).toEqual([{ type: "answer", session: "s1", answers: ["yes"], tool_call_id: "t1" }]);
    expect(a.closed() && b.closed()).toBe(true);
    expect(sentence(outcome)).toBeNull();
  });

  it("says when the request was already answered", async () => {
    const b = fakeLink(["s1"], () => ({ type: "answered", id: "s1", tool_call_id: "t1", ok: false }));
    const outcome = await answerFromNotice(
      { session: "s1", ask, action: "choice:1" },
      { computers: async () => [computer("b")], last: () => null, open: () => (queueMicrotask(b.open), b.link) },
    );
    expect(outcome).toEqual({ k: "gone" });
    expect(keepsButtons(outcome)).toBe(false);
  });

  it("is unsure, and keeps the buttons, when the computer never confirms", async () => {
    const b = fakeLink(["s1"], () => null);
    const pending = answerFromNotice(
      { session: "s1", ask, action: "choice:1" },
      { computers: async () => [computer("b")], last: () => null, open: () => (queueMicrotask(b.open), b.link) },
    );
    await jest.advanceTimersByTimeAsync(30_000);
    const outcome = await pending;
    expect(outcome.k).toBe("unsure");
    expect(sentence(outcome)).toBe("B didn't confirm your answer. Open the session to check.");
    expect(keepsButtons(outcome)).toBe(true);
  });

  it("goes on to the next computer when one never shows its inbox", async () => {
    const silent = fakeLink(["s1"], () => null);
    const b = fakeLink(["s1"], () => ({ type: "answered", id: "s1", tool_call_id: "t1", ok: true }));
    const pending = answerFromNotice(
      { session: "s1", ask, action: "choice:0" },
      {
        computers: async () => [computer("silent"), computer("b")],
        last: () => null,
        open: (c) => (c.label === "b" ? (queueMicrotask(b.open), b.link) : silent.link),
      },
    );
    await jest.advanceTimersByTimeAsync(FIND_MS + 1);
    expect(await pending).toEqual({ k: "answered" });
    expect(silent.sent).toEqual([]);
  });

  it("sends nothing for an empty answer, signed out, or with no computer online", async () => {
    const none: AnswerDeps = { computers: async () => [computer("a", false)], last: () => null, open: () => fail("opened") };
    const typed = readAsk({ type: "question", tool_call_id: "t", choices: [] })!;
    expect(await answerFromNotice({ session: "s1", ask: typed, action: "reply", typed: " " }, none)).toEqual({ k: "notSent", why: "Not sent: the answer was empty." });
    expect(await answerFromNotice({ session: "s1", ask, action: "choice:0" }, { ...none, computers: async () => null })).toEqual({
      k: "notSent",
      why: "Not sent: sign in to Arakun again.",
    });
    expect((await answerFromNotice({ session: "s1", ask, action: "choice:0" }, none)).k).toBe("notSent");
  });
});
