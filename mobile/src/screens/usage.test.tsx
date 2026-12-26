// The scenarios of phone/src/routes/usage.test.tsx. The agents' drawn marks
// are the page's SVG files; here every agent has its initial.
import { act, fireEvent, render, screen } from "@testing-library/react-native";

import { LinkContext } from "../lib/link";
import { LOADING_DELAY_MS } from "../ui";
import { heldLink, type HeldLink } from "./demo";
import { barTone, Usage } from "./Usage";

jest.mock("expo-router", () => ({ useRouter: () => ({ canGoBack: () => true, back: jest.fn(), replace: jest.fn() }) }));

const asks = (link: HeldLink) => link.sent.filter((m) => (m as { type: string }).type === "usage").length;

function show(link: HeldLink) {
  return render(
    <LinkContext.Provider value={link}>
      <Usage />
    </LinkContext.Provider>,
  );
}

describe("plan limits", () => {
  afterEach(() => jest.useRealTimers());

  it("asks again every minute while shown and connected", async () => {
    jest.useFakeTimers();
    const link = heldLink();
    const { unmount } = await show(link);
    expect(asks(link)).toBe(1);
    await act(async () => jest.advanceTimersByTime(60_000));
    expect(asks(link)).toBe(2);

    await act(async () => link.set({ connected: false }));
    await act(async () => jest.advanceTimersByTime(120_000));
    expect(asks(link)).toBe(2);

    await act(async () => link.set({ connected: true }));
    expect(asks(link)).toBe(3);
    await act(async () => jest.advanceTimersByTime(60_000));
    expect(asks(link)).toBe(4);

    await unmount();
    await act(async () => jest.advanceTimersByTime(120_000));
    expect(asks(link)).toBe(4);
  });

  it("asks again on Refresh", async () => {
    const link = heldLink();
    await show(link);
    await fireEvent.press(screen.getByRole("button", { name: "Refresh" }));
    expect(asks(link)).toBe(2);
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
      type: "usage" as const,
      agents: [
        card("claude", "Claude Code", "5-hour limit", 32),
        card("codex", "Codex", "Weekly limit", 40),
        card("opencode", "OpenCode Go", "Monthly limit", 75),
        card("devin", "Devin", "Daily", 100),
        card("someday", "Someday Agent", "Hourly", 5),
      ],
    };
    await show(heldLink({ usage }));
    expect(screen.getAllByTestId("usage-card")).toHaveLength(5);
    for (const name of ["Claude Code", "Codex", "OpenCode Go", "Devin", "Someday Agent", "Hourly"]) screen.getByText(name);
    expect(screen.getByText("32% · resets in 10m")).toBeTruthy();
    // Two letters each, so Claude Code and Codex differ; an agent this app does not know gets its own.
    expect(screen.getByTestId("mark-someday")).toHaveTextContent("SA");
    expect(screen.getByTestId("mark-claude")).toHaveTextContent("CC");
    expect(screen.getByTestId("mark-codex")).toHaveTextContent("Co");
    // Near and at the limit the bar takes a status color, whatever the agent.
    expect(screen.getByTestId("fill-high")).toBeTruthy();
    expect(screen.getByTestId("fill-full")).toBeTruthy();
    expect(screen.getByRole("progressbar", { name: "Daily" }).props.accessibilityValue).toEqual({ min: 0, max: 100, now: 100 });
  });

  it("says when an agent is not signed in, with its note", async () => {
    const usage = { type: "usage" as const, agents: [{ agent: "codex", name: "Codex", signed_in: false, note: "Run codex login on the computer." }] };
    await show(heldLink({ usage }));
    expect(screen.getByText("Not signed in")).toBeTruthy();
    expect(screen.getByText("Run codex login on the computer.")).toBeTruthy();
  });

  it("says it is reading them until the computer answers", async () => {
    jest.useFakeTimers();
    await show(heldLink());
    await act(async () => jest.advanceTimersByTime(LOADING_DELAY_MS));
    expect(screen.getByText("Reading plan limits")).toBeTruthy();
    expect(screen.queryByTestId("usage-card")).toBeNull();
  });
});

describe("the bar's color", () => {
  it("is calm until 70%, then high, then full at the limit", () => {
    expect([barTone(69), barTone(70), barTone(99), barTone(100), barTone(140)]).toEqual(["calm", "high", "high", "full", "full"]);
  });
});
