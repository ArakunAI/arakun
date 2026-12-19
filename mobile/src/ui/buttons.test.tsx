import * as Haptics from "expo-haptics";
import { act, fireEvent, render, screen } from "@testing-library/react-native";

import { tokens } from "../theme";
import { Button, Fab, IconButton } from "./Button";
import { HoldButton } from "./HoldButton";
import { Text } from "./Text";
import { lastToast } from "./toast";

describe("Text", () => {
  it("takes its size from the theme, so the system text size scales it", async () => {
    await render(<Text variant="headline">Sessions</Text>);
    const text = screen.getByText("Sessions");
    expect(text).toHaveStyle({ fontSize: tokens.text.mBody, fontFamily: "Geist SemiBold" });
    // Nothing caps the scale.
    expect(text.props.maxFontSizeMultiplier).toBeUndefined();
  });
});

describe("Fab", () => {
  it("is a button named by its label, with the hold as a second way and an action for screen readers", async () => {
    const onPress = jest.fn();
    const onLongPress = jest.fn();
    await render(<Fab icon="add01" label="New session" onPress={onPress} onLongPress={onLongPress} />);
    const fab = screen.getByRole("button", { name: "New session" });
    await fireEvent.press(fab);
    await fireEvent(fab, "longPress");
    expect(onPress).toHaveBeenCalledTimes(1);
    expect(onLongPress).toHaveBeenCalledTimes(1);
    await fireEvent(fab, "accessibilityAction", { nativeEvent: { actionName: "longpress" } });
    expect(onLongPress).toHaveBeenCalledTimes(2);
  });

  it("does nothing while turned off", async () => {
    const onPress = jest.fn();
    await render(<Fab icon="add01" label="New session" onPress={onPress} disabled />);
    expect(screen.getByRole("button", { name: "New session" })).toBeDisabled();
    await fireEvent.press(screen.getByRole("button", { name: "New session" }));
    expect(onPress).not.toHaveBeenCalled();
  });
});

describe("Button", () => {
  it("is a button named by its words, and presses", async () => {
    const onPress = jest.fn();
    await render(<Button label="Try again" onPress={onPress} kind="outline" />);
    await fireEvent.press(screen.getByRole("button", { name: "Try again" }));
    expect(onPress).toHaveBeenCalledTimes(1);
  });

  it("can name itself apart from buttons with the same words", async () => {
    await render(<Button label="Retry" accessibilityLabel="Retry: run the tests" onPress={() => {}} small kind="outline" />);
    expect(screen.getByRole("button", { name: "Retry: run the tests" })).toBeTruthy();
    expect(screen.getByText("Retry")).toBeTruthy();
  });

  it("says when it is turned off or busy, and does not press then", async () => {
    const onPress = jest.fn();
    await render(
      <>
        <Button label="Send" onPress={onPress} disabled />
        <Button label="Sending" onPress={onPress} busy />
      </>,
    );
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Sending" })).toBeBusy();
    await fireEvent.press(screen.getByRole("button", { name: "Send" }));
    expect(onPress).not.toHaveBeenCalled();
  });

  it("names an icon button by what it does", async () => {
    const onPress = jest.fn();
    await render(<IconButton icon="arrow-left01" label="Back" onPress={onPress} />);
    await fireEvent.press(screen.getByRole("button", { name: "Back" }));
    expect(onPress).toHaveBeenCalled();
  });

  it("keeps the name and the off state of an amber icon button", async () => {
    const onPress = jest.fn();
    await render(<IconButton primary icon="arrow-up02" label="Send" disabled onPress={onPress} />);
    const send = screen.getByRole("button", { name: "Send" });
    expect(send).toBeDisabled();
    await fireEvent.press(send);
    expect(onPress).not.toHaveBeenCalled();
  });
});

describe("Hold to allow", () => {
  beforeEach(() => jest.useFakeTimers());
  afterEach(() => jest.useRealTimers());

  const hold = async (ms: number) => {
    const button = screen.getByRole("button", { name: "Hold to allow, or press twice" });
    await fireEvent(button, "pressIn");
    await act(async () => {
      jest.advanceTimersByTime(ms);
    });
    return button;
  };

  it("fires only once the finger has stayed down for motion.hold", async () => {
    const onDone = jest.fn();
    await render(<HoldButton onDone={onDone} />);
    const button = await hold(tokens.motion.hold - 1);
    expect(onDone).not.toHaveBeenCalled();
    await act(async () => {
      jest.advanceTimersByTime(1);
    });
    expect(onDone).toHaveBeenCalledTimes(1);
    // The hand feels that it went through.
    expect(Haptics.notificationAsync).toHaveBeenCalledWith(Haptics.NotificationFeedbackType.Success);
    // Letting go after it answered answers nothing more.
    await fireEvent(button, "pressOut");
    await fireEvent.press(button);
    expect(onDone).toHaveBeenCalledTimes(1);
  });

  it("does not fire on a quick tap, and says to hold", async () => {
    const onDone = jest.fn();
    await render(<HoldButton onDone={onDone} />);
    const button = await hold(200);
    await fireEvent(button, "pressOut");
    await fireEvent(button, "press", { nativeEvent: {} });
    await act(async () => {
      jest.advanceTimersByTime(tokens.motion.hold * 2);
    });
    expect(onDone).not.toHaveBeenCalled();
    expect(lastToast()).toBe("Hold to allow");
  });

  it("names what it allows, where several are on one screen", async () => {
    await render(<HoldButton onDone={() => {}} subject="Fix the relay" />);
    expect(screen.getByRole("button", { name: "Hold to allow, or press twice, Fix the relay" })).toBeTruthy();
  });

  it("fires on a screen reader's second activation, not its first", async () => {
    const onDone = jest.fn();
    await render(<HoldButton onDone={onDone} />);
    const activate = { nativeEvent: { actionName: "activate" } };
    await fireEvent(screen.getByRole("button", { name: "Hold to allow, or press twice" }), "accessibilityAction", activate);
    expect(onDone).not.toHaveBeenCalled();
    await fireEvent(screen.getByRole("button", { name: "Press again to allow" }), "accessibilityAction", activate);
    expect(onDone).toHaveBeenCalledTimes(1);
  });

  it("fires on a second key press, which a keyboard on the web makes", async () => {
    const onDone = jest.fn();
    await render(<HoldButton onDone={onDone} />);
    const key = { nativeEvent: { key: "Enter" } };
    await fireEvent(screen.getByRole("button", { name: "Hold to allow, or press twice" }), "press", key);
    expect(onDone).not.toHaveBeenCalled();
    await fireEvent(screen.getByRole("button", { name: "Press again to allow" }), "press", key);
    expect(onDone).toHaveBeenCalledTimes(1);
  });

  it("forgets the first press after a while", async () => {
    const onDone = jest.fn();
    await render(<HoldButton onDone={onDone} />);
    const activate = { nativeEvent: { actionName: "activate" } };
    await fireEvent(screen.getByRole("button", { name: "Hold to allow, or press twice" }), "accessibilityAction", activate);
    await act(async () => {
      jest.advanceTimersByTime(3000);
    });
    expect(screen.getByRole("button", { name: "Hold to allow, or press twice" })).toBeTruthy();
  });
});
