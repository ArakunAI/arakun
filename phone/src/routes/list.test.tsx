import { act, fireEvent, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LOADING_DELAY_MS } from "../components/states";
import { needsYou } from "../../../mobile/src/lib/sessions";
import { fakeLink, renderScreen, widthIs } from "../test/screen";
import { SessionList } from "./list";

const now = Math.floor(Date.now() / 1000);
const row = (id: string, status: string, over = {}) => ({ id, title: `t-${id}`, agent: "claude", status, project: "web", updated: now - 120, ...over });
const inbox = [
  row("a", "working"),
  row("b", "idle", { project: "api" }),
  row("c", "needs_input", { asks: { kind: "permission", text: "rm x" } }),
  row("d", "error", { agent: "codex" }),
  row("e", "idle"),
] as never;

const groups = () =>
  screen.getAllByRole("region").map((g) => [within(g).getByRole("heading").textContent, ...[...g.querySelectorAll(".srow .t")].map((t) => t.textContent)]);

afterEach(() => vi.unstubAllGlobals());

describe("the list", () => {
  it("puts what needs you first, then the rest by project", async () => {
    widthIs(390);
    await renderScreen(<SessionList />, "/inbox", fakeLink({ inbox, host: "mbp" }));
    expect(groups()).toEqual([
      ["Needs you · 2", "t-c", "t-d"],
      ["web", "t-a", "t-e"],
      ["api", "t-b"],
    ]);
  });

  it("says each state in words next to its mark", async () => {
    await renderScreen(<SessionList />, "/inbox", fakeLink({ inbox, host: "mbp" }));
    const line = (id: string) => screen.getByRole("button", { name: new RegExp(`^t-${id}`) });
    expect(line("c").textContent).toContain("Needs you · Run: rm x");
    expect(line("c").querySelector(".mark.needs")).toBeTruthy();
    expect(line("a").textContent).toContain("Working · Claude Code");
    expect(line("a").querySelector(".mark.working")).toBeTruthy();
    expect(line("d").textContent).toContain("Failed");
    expect(line("d").textContent).toContain("Codex · 2m ago");
    expect(line("d").querySelector(".mark.failed")).toBeTruthy();
    expect(line("e").textContent).toContain("Done · 2m ago");
    expect(line("e").querySelector(".mark")).toBeNull();
  });

  it("searches titles and projects, and says what found nothing", async () => {
    await renderScreen(<SessionList />, "/inbox", fakeLink({ inbox, host: "mbp" }));
    const box = screen.getByRole("searchbox", { name: "Search sessions" });
    fireEvent.change(box, { target: { value: "API" } });
    expect(groups()).toEqual([["api", "t-b"]]);
    fireEvent.change(box, { target: { value: "billing" } });
    expect(screen.queryAllByRole("region")).toEqual([]);
    // Not empty: no button, only what found nothing.
    expect(screen.getByText("No sessions match “billing”").closest(".empty")!.querySelector("button")).toBeNull();
  });

  it("says there are no sessions yet, and how to start one", async () => {
    await renderScreen(<SessionList />, "/inbox", fakeLink({ inbox: [], host: "mbp" }));
    expect(screen.getByText("No sessions yet")).toBeTruthy();
    expect(screen.getByText("Start one with +, or on the computer.")).toBeTruthy();
  });

  it("shows nothing for the first 400 ms, then what it reads", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      await renderScreen(<SessionList />, "/inbox", fakeLink());
      await act(async () => vi.advanceTimersByTime(LOADING_DELAY_MS - 50));
      expect(screen.queryByText("Reading sessions")).toBeNull();
      await act(async () => vi.advanceTimersByTime(50));
      expect(screen.getByText("Reading sessions")).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });

  it("says what failed, and Try again, when the computer is away before its list came", async () => {
    const link = fakeLink({ connected: false, pcOffline: now - 600 });
    link.retryNow = vi.fn();
    await renderScreen(<SessionList />, "/inbox", link);
    expect(screen.getByRole("alert").textContent).toContain("Couldn't reach the computer");
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(link.retryNow).toHaveBeenCalled();
  });

  it("keeps the list readable under the offline banner", async () => {
    const link = fakeLink({ inbox, host: "mbp" });
    await renderScreen(<SessionList />, "/inbox", link);
    link.set({ connected: false });
    expect(screen.getAllByRole("status").some((s) => /^Offline since /.test(s.textContent ?? ""))).toBe(true);
    expect(groups()).toHaveLength(3);
    link.set({ connected: true });
    expect(screen.getAllByRole("status").some((s) => /Offline/.test(s.textContent ?? ""))).toBe(false);
  });

  it("opens a session through the link", async () => {
    const link = fakeLink({ inbox, host: "mbp" });
    const { router } = await renderScreen(<SessionList />, "/inbox", link);
    fireEvent.click(screen.getByRole("button", { name: /^t-a/ }));
    expect(link.sent).toEqual([{ type: "open", session: "a" }]);
    await act(() => new Promise((r) => setTimeout(r, 0)));
    expect(router.state.location.pathname).toBe("/s/a");
  });

  it("marks a muted session with a bell that is off", async () => {
    await renderScreen(<SessionList />, "/inbox", fakeLink({ inbox, host: "mbp", me: { muted: ["b"] } as never }));
    expect(within(screen.getByRole("button", { name: /^t-b/ })).getByRole("img", { name: "Muted" })).toBeTruthy();
  });
});

describe("needsYou", () => {
  it("is true for a question, a permission and an error", () => {
    expect(needsYou({ status: "needs_input" })).toBe(true);
    expect(needsYou({ status: "error" })).toBe(true);
    expect(needsYou({ status: "idle" })).toBe(false);
    expect(needsYou({ status: "working" })).toBe(false);
  });
});
