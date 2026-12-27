import { act, fireEvent, render, screen } from "@testing-library/react-native";
import { AccessibilityInfo, StyleSheet, View } from "react-native";

import { tokens } from "../theme";
import { Fold } from "./Fold";
import { Segments } from "./Segments";
import { Text } from "./Text";

const less = (on: boolean) => jest.spyOn(AccessibilityInfo, "isReduceMotionEnabled").mockResolvedValue(on);
const wait = (ms: number) => act(async () => void jest.advanceTimersByTime(ms));

beforeEach(() => {
  jest.useFakeTimers();
  less(false);
});
afterEach(() => {
  jest.useRealTimers();
  jest.restoreAllMocks();
});

describe("Segments", () => {
  const options = [
    { key: "once", label: "Only this time" },
    { key: "keychain", label: "Keychain" },
  ] as const;

  it("says what they choose and which one is picked", async () => {
    const onChange = jest.fn();
    await render(<Segments label="Keep it" options={options} value="once" onChange={onChange} />);
    expect(screen.getByLabelText("Keep it").props.accessibilityRole).toBe("radiogroup");
    expect(screen.getByRole("radio", { name: "Only this time" })).toBeChecked();
    expect(screen.getByRole("radio", { name: "Keychain" })).not.toBeChecked();
    await fireEvent.press(screen.getByRole("radio", { name: "Keychain" }));
    expect(onChange).toHaveBeenCalledWith("keychain");
  });

  it("takes no press while it is off", async () => {
    const onChange = jest.fn();
    await render(<Segments label="Keep it" options={options} value="once" onChange={onChange} disabled />);
    await fireEvent.press(screen.getByRole("radio", { name: "Keychain" }));
    expect(onChange).not.toHaveBeenCalled();
  });
});

describe("Fold", () => {
  const box = (open: boolean, words = "Hosts") => (
    <View testID="column">
      <Fold open={open} gap={8}>
        <Text>{words}</Text>
      </Fold>
    </View>
  );
  const hidden = { includeHiddenElements: true };
  /** The style of the part that moves. */
  const face = () => StyleSheet.flatten((screen.getByTestId("column").children[0] as unknown as { props: { style: object } }).props.style) as { height?: number; marginTop?: number } | undefined;

  it("unfolds to its own height, and then keeps the height of what is in it", async () => {
    const { rerender } = await render(box(false));
    expect(screen.queryByText("Hosts", hidden)).toBeNull();
    await rerender(box(true));
    await fireEvent(screen.getByText("Hosts").parent!, "layout", { nativeEvent: { layout: { height: 100 } } });
    await wait(tokens.motion.base / 2);
    expect(face()!.height).toBeGreaterThan(0);
    expect(face()!.height).toBeLessThan(100);
    expect(face()!.marginTop).toBeLessThan(0);
    await wait(tokens.motion.base);
    expect(face()?.height).toBeUndefined();
  });

  it("folds with what it had, out of reach, and is gone after", async () => {
    const { rerender } = await render(box(true));
    await rerender(box(false, "Something else"));
    expect(screen.queryByText("Hosts")).toBeNull();
    expect(screen.getByText("Hosts", hidden)).toBeTruthy();
    expect(screen.queryByText("Something else", hidden)).toBeNull();
    await wait(tokens.motion.base * 2);
    expect(screen.queryByText("Hosts", hidden)).toBeNull();
  });

  it("holds still with Reduce Motion", async () => {
    less(true);
    const { rerender } = await render(box(false));
    await rerender(box(true));
    expect(face()?.height).toBeUndefined();
    await rerender(box(false));
    expect(screen.queryByText("Hosts", hidden)).toBeNull();
  });
});
