import { act, fireEvent, render, screen } from "@testing-library/react-native";
import { AccessibilityInfo } from "react-native";
import * as Clipboard from "expo-clipboard";

import { Empty, Failed, Loading, LOADING_DELAY_MS, OfflineBanner } from "./states";
import { lastToast } from "./toast";

jest.mock("expo-clipboard", () => ({ setStringAsync: jest.fn(() => Promise.resolve(true)) }));

// The raccoon in Empty draws one frame, not a loop.
beforeEach(() => jest.spyOn(global, "requestAnimationFrame").mockImplementation(() => 0));
afterEach(() => jest.restoreAllMocks());

describe("Empty", () => {
  it("says what is missing as a heading, how to add one, and has one button", async () => {
    const onPress = jest.fn();
    await render(<Empty title="No sessions yet" hint="Start one with +." action={{ label: "New session", onPress }} />);
    expect(screen.getByRole("header", { name: "No sessions yet" })).toBeTruthy();
    expect(screen.getByText("Start one with +.")).toBeTruthy();
    await fireEvent.press(screen.getByRole("button", { name: "New session" }));
    expect(onPress).toHaveBeenCalled();
    // The raccoon only decorates here.
    expect(screen.queryByRole("image")).toBeNull();
  });
});

describe("Loading", () => {
  beforeEach(() => jest.useFakeTimers());
  afterEach(() => jest.useRealTimers());

  it("shows nothing for the first 400 ms, then what is being read", async () => {
    await render(<Loading what="Reading sessions" />);
    expect(screen.queryByText("Reading sessions")).toBeNull();
    await act(async () => {
      jest.advanceTimersByTime(LOADING_DELAY_MS);
    });
    expect(screen.getByRole("progressbar", { name: "Reading sessions" })).toBeTruthy();
  });
});

describe("Failed", () => {
  it("tells a screen reader what failed and why, with Try again", async () => {
    const announce = jest.spyOn(AccessibilityInfo, "announceForAccessibility");
    const onRetry = jest.fn();
    await render(<Failed title="Couldn't read the sessions" why="The computer did not answer." onRetry={onRetry} />);
    expect(announce).toHaveBeenCalledWith("Couldn't read the sessions. The computer did not answer.");
    expect(screen.getByRole("header", { name: "Couldn't read the sessions" })).toBeTruthy();
    expect(screen.getByText("The computer did not answer.")).toBeTruthy();
    await fireEvent.press(screen.getByRole("button", { name: "Try again" }));
    expect(onRetry).toHaveBeenCalled();
  });

  it("folds the details, and copies them", async () => {
    await render(<Failed title="Couldn't start the session" details="exit code 127" />);
    expect(screen.queryByText("exit code 127")).toBeNull();
    const details = screen.getByRole("button", { name: "Details" });
    expect(details).toBeCollapsed();
    await fireEvent.press(details);
    expect(details).toBeExpanded();
    expect(screen.getByText("exit code 127")).toBeTruthy();
    await fireEvent.press(screen.getByRole("button", { name: "Copy" }));
    expect(Clipboard.setStringAsync).toHaveBeenCalledWith("exit code 127");
    expect(lastToast()).toBe("Copied");
  });
});

describe("OfflineBanner", () => {
  it("says what can't be reached and goes once the line is empty", async () => {
    const announce = jest.spyOn(AccessibilityInfo, "announceForAccessibility");
    const { rerender } = await render(<OfflineBanner line="Offline since 14:02" note="What you see may be out of date." />);
    expect(announce).toHaveBeenCalledWith("Offline since 14:02");
    expect(screen.getByText("What you see may be out of date.")).toBeTruthy();
    await rerender(<OfflineBanner line="" />);
    expect(screen.queryByText("Offline since 14:02")).toBeNull();
  });
});
