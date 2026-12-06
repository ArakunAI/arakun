import { act, fireEvent, render, screen } from "@testing-library/react-native";

import type { Entry, Session } from "../../lib/model";
import { EntryContext } from "./Entry";
import { Transcript } from "./Transcript";

// The scenarios of phone/src/components/session/Transcript.test.tsx that are
// not about the page's own layout: measured heights and the keyboard's
// context menu are the browser's.

const session = (entries: Entry[], from = 0): Session => ({
  id: "a",
  title: "",
  agent: "claude",
  status: "working",
  count: from + entries.length,
  from,
  entries,
  permission: null,
  question: null,
  place: "",
});

const notice = (text: string): Entry => ({ type: "notice", text });
const tool = (title: string, over: Entry = {}): Entry => ({ type: "tool", title, status: "completed", output: `out of ${title}`, ...over });

async function mount(s: Session, onLoadOlder = jest.fn()) {
  const props = { loadingOlder: false, onLoadOlder, pending: null, onHoldBubble: jest.fn() };
  const out = await render(<Transcript session={s} {...props} />);
  return { ...out, again: (next: Session) => act(async () => out.rerender(<Transcript session={next} {...props} />)) };
}

// Inverted, the end is offset 0.
const scrollTo = (y: number) =>
  fireEvent.scroll(screen.getByTestId("transcript"), {
    nativeEvent: { contentOffset: { x: 0, y }, contentSize: { width: 400, height: 2000 }, layoutMeasurement: { width: 400, height: 600 } },
  });

describe("the transcript", () => {
  it("follows new lines while at the end", async () => {
    const first = [notice("a"), notice("b")];
    const { again } = await mount(session(first));
    await scrollTo(0);
    await again(session([...first, notice("c")]));
    expect(screen.getByText("c")).toBeTruthy();
    expect(screen.queryByText(/new$/)).toBeNull();
  });

  it("counts what came while reading further up, and goes back down", async () => {
    const first = [notice("a"), notice("b")];
    const { again } = await mount(session(first));
    await scrollTo(500);
    await again(session([...first, notice("c"), notice("d")]));
    expect(screen.getByText("2 new")).toBeTruthy();
    await fireEvent.press(screen.getByRole("button", { name: "2 new, go to the end" }));
    expect(screen.queryByText("2 new")).toBeNull();
  });

  it("keeps an opened tool call open when earlier entries load", async () => {
    const { again } = await mount(session([tool("t1"), tool("t2")], 1));
    expect(screen.queryByText("out of t1")).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: "t1, done" }));
    expect(screen.getByText("out of t1")).toBeTruthy();
    const s = session([tool("t0"), tool("t1"), tool("t2")], 0);
    await again(s);
    expect(screen.getByText("out of t1")).toBeTruthy();
    expect(screen.queryByText("out of t0")).toBeNull();
    expect(screen.getByRole("button", { name: "t1, done" })).toBeExpanded();
  });

  it("opens a failed tool call, with its exit code", async () => {
    await mount(session([tool("cargo", { status: "failed", command: "cargo test", exit_code: 101 })]));
    expect(screen.getByRole("button", { name: "Ran cargo test, failed" })).toBeExpanded();
    expect(screen.getByText("out of cargo\n[exit 101]")).toBeTruthy();
  });

  it("shows the pictures a tool returned with its row closed", async () => {
    await mount(session([tool("Screenshot", { images: [{ name: "paste-1.png", url: "/image?s=x&p=paste-1.png" }] })]));
    expect(screen.getByText("paste-1.png")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Screenshot, done" })).not.toBeExpanded();
  });

  it("asks for older entries near the top", async () => {
    const onLoadOlder = jest.fn();
    await mount(session([notice("a")], 50), onLoadOlder);
    await fireEvent(screen.getByTestId("transcript"), "endReached");
    expect(onLoadOlder).toHaveBeenCalled();
  });

  it("draws a plan, a thought and a compacted context", async () => {
    await mount(
      session([
        { type: "plan", entries: [{ status: "completed", content: "Read the code" }, { status: "in_progress", content: "Fix it" }] },
        { type: "thought", text: "Maybe the cache" },
        { type: "compacted", before: 90, after: 20 },
      ]),
    );
    expect(screen.getByLabelText("Read the code, done")).toBeTruthy();
    expect(screen.getByLabelText("Fix it, under way")).toBeTruthy();
    expect(screen.queryByText("Maybe the cache")).toBeNull();
    await fireEvent.press(screen.getByRole("button", { name: "Thought" }));
    expect(screen.getByText("Maybe the cache")).toBeTruthy();
    expect(screen.getByText("Context compacted · 90% → 20%")).toBeTruthy();
  });

  it("counts the files a turn changed, and opens the changes when the screen can", async () => {
    const entries: Entry[] = [
      { type: "user", text: "fix it", elapsed_ms: 65_000 },
      tool("Edit", { diffs: [{ path: "src/a.ts", added: 3, removed: 1 }], added: 3, removed: 1 }),
      tool("Edit", { diffs: [{ path: "src/b.ts", added: 2, removed: 0 }], added: 2, removed: 0 }),
    ];
    const props = { loadingOlder: false, onLoadOlder: jest.fn(), pending: null, onHoldBubble: jest.fn() };
    await render(<Transcript session={session(entries)} {...props} />);
    expect(screen.getByText("Worked for 1m 5s")).toBeTruthy();
    expect(screen.getByText("2 files")).toBeTruthy();
    // Without a way to open them, the count is words, not a button.
    expect(screen.queryByRole("button", { name: "2 files changed" })).toBeNull();
    const onChanges = jest.fn();
    await render(
      <EntryContext.Provider value={{ onChanges }}>
        <Transcript session={session(entries)} {...props} />
      </EntryContext.Provider>,
    );
    await fireEvent.press(screen.getByRole("button", { name: "2 files changed" }));
    expect(onChanges).toHaveBeenCalled();
  });
});
