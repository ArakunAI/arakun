import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "@testing-library/react";
import { fakeLink, renderScreen } from "../test/screen";
import { Usage } from "./usage";

const asks = (link: { sent: unknown[] }) => link.sent.filter((m) => (m as { type: string }).type === "usage").length;

describe("usage", () => {
  // Only the intervals are fake, so the router still loads on real timeouts.
  afterEach(() => vi.useRealTimers());

  it("asks again every minute while shown and connected", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const link = fakeLink();
    const { unmount } = await renderScreen(<Usage />, "/usage", link);
    expect(asks(link)).toBe(1);
    act(() => vi.advanceTimersByTime(60_000));
    expect(asks(link)).toBe(2);

    link.set({ connected: false });
    act(() => vi.advanceTimersByTime(120_000));
    expect(asks(link)).toBe(2);

    link.set({ connected: true });
    expect(asks(link)).toBe(3);
    act(() => vi.advanceTimersByTime(60_000));
    expect(asks(link)).toBe(4);

    unmount();
    act(() => vi.advanceTimersByTime(120_000));
    expect(asks(link)).toBe(4);
  });

  it("shows a card for every agent the computer sends, known or not", async () => {
    const card = (agent: string, name: string, label: string, percent: number) => ({
      agent,
      name,
      signed_in: true,
      rows: [{ label, percent, detail: "resets in 10m" }],
      idle: [],
      tone: "normal",
    });
    const usage = {
      type: "usage",
      agents: [
        card("claude", "Claude Code", "5-hour limit", 32),
        card("codex", "Codex", "Weekly limit", 40),
        card("opencode", "OpenCode Go", "Monthly limit", 75),
        card("devin", "Devin", "Daily", 100),
        card("someday", "Someday Agent", "Hourly", 5),
      ],
    };
    const link = fakeLink({ usage } as never);
    const { container, getByText } = await renderScreen(<Usage />, "/usage", link);
    expect(container.querySelectorAll(".ucard")).toHaveLength(5);
    for (const name of ["Claude Code", "Codex", "OpenCode Go", "Devin", "Someday Agent", "Hourly"]) getByText(name);
    for (const mark of ["codex", "opencode", "devin"]) expect(container.querySelector(`.logo.${mark}`)).not.toBeNull();
    // An agent this page has no mark for gets its initial.
    expect(container.querySelector(".logo.initial")?.textContent).toBe("S");
    // Near and at the limit the bar takes a status color, whatever the agent.
    expect(container.querySelector(".fill.high")).not.toBeNull();
    expect(container.querySelector(".fill.full")).not.toBeNull();
  });
});
