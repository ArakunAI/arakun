import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Entry, Session } from "../../../../mobile/src/lib/model";
import { Transcript } from "./Transcript";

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

const mount = (s: Session) => {
  const props = { loadingOlder: false, onLoadOlder: vi.fn(), pending: null, onHoldBubble: vi.fn() };
  const out = render(<Transcript session={s} {...props} />);
  const log = out.container.querySelector(".log") as HTMLDivElement;
  // jsdom lays nothing out: the list is 100 px high and its content 1000 px.
  Object.defineProperty(log, "clientHeight", { configurable: true, value: 100 });
  Object.defineProperty(log, "scrollHeight", { configurable: true, value: 1000 });
  return { ...out, log, again: (next: Session) => out.rerender(<Transcript session={next} {...props} />) };
};

const frame = () => act(() => new Promise((r) => requestAnimationFrame(() => r(undefined))));
const notice = (text: string): Entry => ({ type: "notice", text });

// jsdom has no ResizeObserver and no layout: rows report the height set here
// for their index, and the test says when the observer fires, as a browser
// does only when a painted size changes.
const painted = new Map<number, number>();
class FakeResizeObserver {
  static all: FakeResizeObserver[] = [];
  nodes = new Set<Element>();
  constructor(private cb: ResizeObserverCallback) {
    FakeResizeObserver.all.push(this);
  }
  observe(n: Element) {
    this.nodes.add(n);
  }
  unobserve(n: Element) {
    this.nodes.delete(n);
  }
  disconnect() {
    this.nodes.clear();
  }
  fire() {
    this.cb([...this.nodes].map((target) => ({ target }) as ResizeObserverEntry), this as unknown as ResizeObserver);
  }
}
const fireRows = () => act(() => FakeResizeObserver.all.forEach((o) => [...o.nodes].some((n) => n.hasAttribute("data-abs")) && o.fire()));
const withLayout = () => {
  vi.stubGlobal("ResizeObserver", FakeResizeObserver);
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(function (this: HTMLElement) {
    return painted.get(Number(this.dataset.abs)) ?? 0;
  });
};
const yAt = (container: HTMLElement, abs: number) => {
  const row = container.querySelector<HTMLElement>(`[data-abs="${abs}"]`);
  return row ? Number(row.style.transform.match(/translateY\((-?[\d.]+)px\)/)![1]) : NaN;
};

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  FakeResizeObserver.all = [];
  painted.clear();
});

describe("Transcript", () => {
  it("follows new lines while at the end", () => {
    const first = [notice("a"), notice("b")];
    const { log, again } = mount(session(first));
    log.scrollTop = 880;
    fireEvent.scroll(log);
    again(session([...first, notice("c")]));
    expect(log.scrollTop).toBe(1000);
    expect(screen.queryByText(/new$/)).toBeNull();
  });

  it("counts what came while reading further up, and goes back down", () => {
    const first = [notice("a"), notice("b")];
    const { log, again } = mount(session(first));
    log.scrollTop = 0;
    fireEvent.scroll(log);
    again(session([...first, notice("c"), notice("d")]));
    expect(log.scrollTop).toBe(0);
    fireEvent.click(screen.getByText("2 new"));
    expect(log.scrollTop).toBe(1000);
    expect(screen.queryByText("2 new")).toBeNull();
  });

  it("keeps an opened tool call open after it scrolled away and back", async () => {
    const tools = Array.from({ length: 60 }, (_, i) => ({ type: "tool", title: `t${i}`, status: "completed", output: "out" }));
    const { log, container } = mount(session(tools));
    log.scrollTop = 0;
    fireEvent.scroll(log);
    await frame();
    const first = () => container.querySelector('[data-abs="0"] details') as HTMLDetailsElement | null;
    first()!.open = true;
    first()!.dispatchEvent(new Event("toggle"));
    log.scrollTop = 2000;
    fireEvent.scroll(log);
    await frame();
    expect(first()).toBeNull();
    log.scrollTop = 0;
    fireEvent.scroll(log);
    await frame();
    expect(first()!.open).toBe(true);
  });

  it("shows the pictures a tool returned with its row closed", () => {
    const shot = { type: "tool", title: "Screenshot", status: "completed", images: [{ name: "paste-1.png", url: "/image?s=x&p=paste-1.png" }] };
    const { container } = mount(session([shot]));
    const pic = container.querySelector(".tpics img") as HTMLImageElement;
    expect(pic.getAttribute("src")).toBe("/image?s=x&p=paste-1.png");
    expect(pic.alt).toBe("paste-1.png");
    expect((container.querySelector("details") as HTMLDetailsElement).open).toBe(false);
  });

  it("keeps a measured height when a streamed entry comes as a new object of the same size", async () => {
    withLayout();
    // Short text the estimate puts at a few lines, painted much taller (a
    // table, a code block): the measured height is all that places what follows.
    const text = "x".repeat(100);
    const tool = { type: "tool", title: "Read", status: "completed" };
    painted.set(0, 400);
    painted.set(1, 38);
    const { log, container, again } = mount(session([{ type: "agent", text }, tool]));
    log.scrollTop = 0;
    fireEvent.scroll(log);
    fireRows();
    await frame();
    expect(yAt(container, 1)).toBe(400);
    // The next words arrive and the row keeps its size, so the observer stays quiet.
    again(session([{ type: "agent", text: text + " more" }, tool]));
    await frame();
    expect(yAt(container, 1)).toBe(400);
  });

  it("measures a drawn entry again when a new object of it changes its size unseen", async () => {
    withLayout();
    const tool = { type: "tool", title: "Read", status: "completed" };
    painted.set(0, 400);
    painted.set(1, 38);
    const { log, container, again } = mount(session([{ type: "agent", text: "a" }, tool]));
    log.scrollTop = 0;
    fireEvent.scroll(log);
    fireRows();
    await frame();
    expect(yAt(container, 1)).toBe(400);
    painted.set(0, 460);
    again(session([{ type: "agent", text: "a b" }, tool]));
    await frame();
    expect(yAt(container, 1)).toBe(460);
  });

  it("asks for older entries near the top", () => {
    const props = { loadingOlder: false, onLoadOlder: vi.fn(), pending: null, onHoldBubble: vi.fn() };
    render(<Transcript session={session([notice("a")], 50)} {...props} />);
    expect(props.onLoadOlder).toHaveBeenCalled();
  });

  it("offers to keep a message of yours from the keyboard", () => {
    const props = { loadingOlder: false, onLoadOlder: vi.fn(), pending: null, onHoldBubble: vi.fn() };
    const { container } = render(<Transcript session={session([{ type: "user", text: "run the tests" }])} {...props} />);
    const bubble = container.querySelector(".entry.user .bubble") as HTMLElement;
    expect(bubble.tabIndex).toBe(0);
    // The menu key and Shift+F10 both send contextmenu to what has focus.
    fireEvent.contextMenu(bubble);
    expect(props.onHoldBubble).toHaveBeenCalledWith("run the tests");
  });

  it("leaves a finger's long press to the hold", () => {
    vi.useFakeTimers();
    const props = { loadingOlder: false, onLoadOlder: vi.fn(), pending: null, onHoldBubble: vi.fn() };
    const { container } = render(<Transcript session={session([{ type: "user", text: "run the tests" }])} {...props} />);
    const bubble = container.querySelector(".entry.user .bubble") as HTMLElement;
    fireEvent.pointerDown(bubble);
    fireEvent.contextMenu(bubble);
    expect(props.onHoldBubble).not.toHaveBeenCalled();
    act(() => void vi.advanceTimersByTime(600));
    expect(props.onHoldBubble).toHaveBeenCalledTimes(1);
    vi.useRealTimers();
  });
});
