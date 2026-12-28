import * as Haptics from "expo-haptics";
import { act, fireEvent, render, screen } from "@testing-library/react-native";
import { AccessibilityInfo, Animated, Dimensions } from "react-native";

import { Card } from "./Card";
import { Chip } from "./Chip";
import { Group, Row, SwitchRow, Toggle } from "./List";
import { Overlay } from "./Overlay";
import { closesOnRelease, Sheet } from "./Sheet";
import { Status, StatusMark } from "./Status";
import { Text } from "./Text";

describe("Sheet", () => {
  it("is a dialog named by its title, with a heading, and the scrim closes it", async () => {
    const onClose = jest.fn();
    await render(
      <Sheet open title="Account" onClose={onClose}>
        <Text>Signed in</Text>
      </Sheet>,
    );
    // Not an accessibility element itself, which would hide what is in it,
    // so it is found by its name, not its role.
    const dialog = screen.getByLabelText("Account");
    expect([dialog.props.role, dialog.props["aria-modal"]]).toEqual(["dialog", true]);
    expect(screen.getByRole("header", { name: "Account" })).toBeTruthy();
    await fireEvent.press(screen.getByRole("button", { name: "Close", includeHiddenElements: true }));
    expect(onClose).toHaveBeenCalledTimes(1);
    // A screen reader closes it with its escape gesture.
    await fireEvent(dialog, "accessibilityEscape");
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("shows nothing while closed", async () => {
    await render(
      <Sheet open={false} title="Account" onClose={() => {}}>
        <Text>Signed in</Text>
      </Sheet>,
    );
    expect(screen.queryByText("Signed in")).toBeNull();
  });
});

describe("Sheet, dragged down", () => {
  beforeEach(() => jest.useFakeTimers());
  afterEach(() => {
    jest.useRealTimers();
    jest.restoreAllMocks();
  });

  // A touch at `y` points down the screen, `t` ms after the first.
  const at = (y: number, t: number, x = 100) => ({ nativeEvent: { pageX: x, pageY: y, timestamp: t } });
  const grip = () => screen.getByTestId("sheet-grip");
  /** A finger put down at 100, moved to each of `to` in turn, and lifted at the last. */
  async function drag(to: [number, number][]) {
    await fireEvent(grip(), "startShouldSetResponderCapture", at(100, 0));
    for (const [y, t] of to) await fireEvent(grip(), "responderMove", at(y, t));
    const [y, t] = to[to.length - 1];
    await fireEvent(grip(), "responderRelease", at(y, t));
    await act(async () => jest.advanceTimersByTime(1000));
  }
  async function open(onClose: () => void) {
    await render(
      <Sheet open title="Account" onClose={onClose}>
        <Text>Signed in</Text>
      </Sheet>,
    );
    await act(async () => jest.advanceTimersByTime(1000));
  }

  it("takes a touch that goes down, not one that goes across or stays", async () => {
    await open(() => {});
    const takes = (x: number, y: number) => {
      const view = grip();
      view.props.onStartShouldSetResponderCapture(at(100, 0));
      return view.props.onMoveShouldSetResponder(at(y, 16, x));
    };
    expect(takes(100, 120)).toBe(true);
    expect(takes(140, 110)).toBe(false);
    expect(takes(100, 103)).toBe(false);
    expect(takes(100, 60)).toBe(false);
  });

  it("closes when let go past a third of the way down", async () => {
    const onClose = jest.fn();
    await open(onClose);
    // The test's sheet has no height of its own, so the window's counts.
    const third = Dimensions.get("window").height / 3;
    jest.mocked(Haptics.impactAsync).mockClear();
    await drag([
      [100 + third / 2, 200],
      [110 + third, 400],
      [120 + third, 450],
    ]);
    expect(onClose).toHaveBeenCalledTimes(1);
    // Felt once, where letting go starts to close it, not at every move past it.
    expect(jest.mocked(Haptics.impactAsync).mock.calls).toEqual([[Haptics.ImpactFeedbackStyle.Soft]]);
  });

  it("settles back from a short, slow drag", async () => {
    const onClose = jest.fn();
    await open(onClose);
    await drag([
      [130, 300],
      [150, 600],
    ]);
    expect(onClose).not.toHaveBeenCalled();
  });

  it("closes on a flick, short as it is", async () => {
    const onClose = jest.fn();
    await open(onClose);
    await drag([
      [120, 10],
      [150, 20],
    ]);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("closes at once with Reduce Motion, where nothing slides", async () => {
    jest.spyOn(AccessibilityInfo, "isReduceMotionEnabled").mockResolvedValue(true);
    const onClose = jest.fn();
    await open(onClose);
    const third = Dimensions.get("window").height / 3;
    await fireEvent(grip(), "startShouldSetResponderCapture", at(100, 0));
    await fireEvent(grip(), "responderMove", at(110 + third, 400));
    await fireEvent(grip(), "responderRelease", at(110 + third, 400));
    expect(onClose).toHaveBeenCalledTimes(1);
    // The kit remembers the system's last answer: leave it as the next test expects it.
    jest.spyOn(AccessibilityInfo, "isReduceMotionEnabled").mockResolvedValue(false);
    await open(() => {});
  });

  it("says when a drag closes", () => {
    expect(closesOnRelease(301, 0, 900)).toBe(true);
    expect(closesOnRelease(300, 0, 900)).toBe(false);
    expect(closesOnRelease(30, 0.7, 900)).toBe(true);
    // A tap that slipped, however fast, and a drag upward close nothing.
    expect(closesOnRelease(10, 2, 900)).toBe(false);
    expect(closesOnRelease(-200, 0, 900)).toBe(false);
  });
});

describe("Group and Row", () => {
  it("labels the group, and a row that presses is a button named by its words", async () => {
    const onPress = jest.fn();
    await render(
      <Group label="Computers">
        <Row title="Studio" detail="Connected" icon="computer" onPress={onPress} chevron />
        <Row title="Version" detail="0.1.0" />
      </Group>,
    );
    expect(screen.getByRole("header", { name: "Computers" })).toBeTruthy();
    await fireEvent.press(screen.getByRole("button", { name: "Studio, Connected" }));
    expect(onPress).toHaveBeenCalled();
    // A row that does nothing is not a button.
    expect(screen.getAllByRole("button")).toHaveLength(1);
    expect(screen.getByText("0.1.0")).toBeTruthy();
  });
});

describe("Row as a setting", () => {
  it("says what it is set to, in the row and in its name", async () => {
    const onPress = jest.fn();
    await render(
      <Group label="Who">
        <Row title="Agent" value="Claude Code" chevron onPress={onPress} />
      </Group>,
    );
    await fireEvent.press(screen.getByRole("button", { name: "Agent, Claude Code" }));
    expect(onPress).toHaveBeenCalled();
    expect(screen.getByText("Claude Code")).toBeTruthy();
  });
});

describe("Chip", () => {
  it("is a radio button when it is one of a row of choices, and says whether it is picked", async () => {
    const onPress = jest.fn();
    await render(<Chip name="Show" label="Working" detail="3" selected={false} onPress={onPress} />);
    const chip = screen.getByRole("radio", { name: "Working · 3" });
    expect(chip.props.accessibilityState).toEqual({ checked: false });
    await fireEvent.press(chip);
    expect(onPress).toHaveBeenCalled();
  });

  it("is a button named by what it sets and its value, and says whether its choices show", async () => {
    const onPress = jest.fn();
    await render(<Chip name="Agent" label="Claude Code" detail="Sonnet" open onPress={onPress} />);
    const chip = screen.getByRole("button", { name: "Agent, Claude Code · Sonnet" });
    expect(chip).toBeExpanded();
    await fireEvent.press(chip);
    expect(onPress).toHaveBeenCalled();
  });

  it("only says its value when there is nothing to choose", async () => {
    await render(<Chip name="Project" label="arakun" />);
    expect(screen.getByLabelText("Project, arakun")).toBeTruthy();
    expect(screen.queryByRole("button")).toBeNull();
  });
});

describe("Row as a choice", () => {
  it("says which one is picked, and a row that can't be picked doesn't press", async () => {
    const onPress = jest.fn();
    await render(
      <Group label="Agent">
        <Row title="Claude Code" selected onPress={onPress} />
        <Row title="Codex" selected={false} onPress={onPress} />
        <Row title="Devin" selected={false} disabled onPress={onPress} />
      </Group>,
    );
    expect(screen.getByRole("button", { name: "Claude Code" })).toBeSelected();
    expect(screen.getByRole("button", { name: "Codex" })).not.toBeSelected();
    expect(screen.getByRole("button", { name: "Devin" })).toBeDisabled();
    await fireEvent.press(screen.getByRole("button", { name: "Devin" }));
    expect(onPress).not.toHaveBeenCalled();
  });
});

describe("Toggle", () => {
  it("is a switch named by its title that says whether it is on, the whole row its target", async () => {
    const onChange = jest.fn();
    await render(
      <Group label="Notifications">
        <Toggle title="Turn finished" on onChange={onChange} />
        <Toggle title="Something went wrong" on={false} onChange={onChange} />
        <Toggle title="Needs you" on={false} disabled onChange={onChange} />
      </Group>,
    );
    expect(screen.getByRole("switch", { name: "Turn finished" })).toBeChecked();
    expect(screen.getByRole("switch", { name: "Something went wrong" })).not.toBeChecked();
    await fireEvent.press(screen.getByRole("switch", { name: "Turn finished" }));
    expect(onChange).toHaveBeenLastCalledWith(false);
    await fireEvent.press(screen.getByRole("switch", { name: "Something went wrong" }));
    expect(onChange).toHaveBeenLastCalledWith(true);
    await fireEvent.press(screen.getByRole("switch", { name: "Needs you" }));
    expect(onChange).toHaveBeenCalledTimes(2);
  });
});

describe("SwitchRow", () => {
  it("is a button that opens and a switch next to it, each with its name", async () => {
    const onPress = jest.fn();
    const onChange = jest.fn();
    await render(
      <Group label="Automations">
        <SwitchRow title="Nightly tests" detail="Daily at 02:00" state="failed" line="Failed today 02:04" onPress={onPress} on onChange={onChange} />
        <SwitchRow title="Run the tests" detail="By hand" onPress={onPress} />
        <SwitchRow title="Changelog" onPress={onPress} on={false} onChange={onChange} disabled />
      </Group>,
    );
    await fireEvent.press(screen.getByRole("button", { name: "Nightly tests, Daily at 02:00, Failed today 02:04" }));
    expect(onPress).toHaveBeenCalledTimes(1);
    expect(onChange).not.toHaveBeenCalled();
    expect(screen.getByRole("switch", { name: "Nightly tests" })).toBeChecked();
    await fireEvent.press(screen.getByRole("switch", { name: "Nightly tests" }));
    expect(onChange).toHaveBeenLastCalledWith(false);
    // Nothing to turn off, so no switch.
    expect(screen.queryByRole("switch", { name: "Run the tests" })).toBeNull();
    // Can't be turned now, and still opens.
    await fireEvent.press(screen.getByRole("switch", { name: "Changelog" }));
    expect(onChange).toHaveBeenCalledTimes(1);
    await fireEvent.press(screen.getByRole("button", { name: "Changelog" }));
    expect(onPress).toHaveBeenCalledTimes(2);
  });
});

describe("Card", () => {
  it("is a button only when it presses, named by its label", async () => {
    const onPress = jest.fn();
    await render(
      <>
        <Card onPress={onPress} label="Fix the login bug, Needs you">
          <Text>Fix the login bug</Text>
        </Card>
        <Card>
          <Text>Just words</Text>
        </Card>
      </>,
    );
    await fireEvent.press(screen.getByRole("button", { name: "Fix the login bug, Needs you" }));
    expect(onPress).toHaveBeenCalled();
    expect(screen.getAllByRole("button")).toHaveLength(1);
  });
});

describe("Status", () => {
  afterEach(() => jest.restoreAllMocks());

  it("says the state in words, never by color alone", async () => {
    await render(
      <>
        <Status state="working" detail="2 min" />
        <Status state="needsYou" detail="Run npm test?" />
        <Status state="done" detail="5 min ago" />
        <Status state="failed" />
      </>,
    );
    for (const words of ["Working · 2 min", "Needs you · Run npm test?", "Done · 5 min ago", "Failed"]) {
      expect(screen.getByLabelText(words)).toBeTruthy();
    }
    // Done has no mark.
    expect(screen.queryByTestId("mark-done")).toBeNull();
  });

  it("pulses while working, and holds still with Reduce Motion", async () => {
    const loop = jest.spyOn(Animated, "loop");
    await render(<StatusMark state="working" />);
    expect(loop).toHaveBeenCalled();

    loop.mockClear();
    jest.spyOn(AccessibilityInfo, "isReduceMotionEnabled").mockResolvedValue(true);
    await render(<StatusMark state="working" />);
    // The first frame cannot know yet; after the answer the loop stops and none starts again.
    loop.mockClear();
    await render(<StatusMark state="working" />);
    expect(loop).not.toHaveBeenCalled();
  });
});

describe("Overlay", () => {
  it("is a dialog named by its title, with a heading and a named way out", async () => {
    const onClose = jest.fn();
    await render(
      <Overlay open title="Table" detail="3 rows" onClose={onClose}>
        <Text>Rows</Text>
      </Overlay>,
    );
    const dialog = screen.getByLabelText("Table");
    expect([dialog.props.role, dialog.props["aria-modal"]]).toEqual(["dialog", true]);
    expect(screen.getByRole("header", { name: "Table" })).toBeTruthy();
    expect(screen.getByText("3 rows")).toBeTruthy();
    await fireEvent.press(screen.getByRole("button", { name: "Close" }));
    expect(onClose).toHaveBeenCalledTimes(1);
    await fireEvent(dialog, "accessibilityEscape");
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("offers Back under its own name when it is a step into the screen", async () => {
    const onClose = jest.fn();
    await render(
      <Overlay open back closeLabel="Back to the session" title="Explore" onClose={onClose}>
        <Text>Steps</Text>
      </Overlay>,
    );
    await fireEvent.press(screen.getByRole("button", { name: "Back to the session" }));
    expect(onClose).toHaveBeenCalled();
  });

  it("shows nothing while closed", async () => {
    await render(
      <Overlay open={false} title="Table" onClose={() => {}}>
        <Text>Rows</Text>
      </Overlay>,
    );
    expect(screen.queryByText("Rows")).toBeNull();
  });
});
