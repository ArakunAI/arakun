import { fireEvent, render, screen } from "@testing-library/react-native";
import { AccessibilityInfo, Animated } from "react-native";

import { Card } from "./Card";
import { Chip } from "./Chip";
import { Group, Row, Toggle } from "./List";
import { Overlay } from "./Overlay";
import { Sheet } from "./Sheet";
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
