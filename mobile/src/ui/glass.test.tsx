// Liquid Glass on iOS (the tests run as iOS): glass where the system has it,
// the theme's solid fill where it has not or Reduce Transparency is on. The
// controls on it keep their role and name either way.
import { act, fireEvent, render, screen } from "@testing-library/react-native";
import { AccessibilityInfo, Text } from "react-native";

import { useTheme } from "../theme";
import { Fab, IconButton } from "./Button";
import { Glass } from "./Glass";

let mockAvailable = true;
jest.mock("expo-glass-effect", () => {
  const { View } = jest.requireActual("react-native");
  return {
    GlassView: (props: object) => <View testID="glass" {...props} />,
    isLiquidGlassAvailable: () => mockAvailable,
  };
});

async function settle() {
  await act(async () => {});
}

beforeEach(() => {
  mockAvailable = true;
  jest.spyOn(AccessibilityInfo, "isReduceTransparencyEnabled").mockResolvedValue(false);
});
afterEach(() => jest.restoreAllMocks());

describe("Glass", () => {
  it("is the system's glass, in the app's scheme, with the tint it is given", async () => {
    let dark: boolean | undefined;
    function Scheme() {
      dark = useTheme().dark;
      return null;
    }
    await render(
      <>
        <Scheme />
        <Glass fill="#123456" tint="#ff0000" interactive>
          <Text>on glass</Text>
        </Glass>
      </>,
    );
    await settle();
    const glass = screen.getByTestId("glass");
    expect(glass.props).toMatchObject({ glassEffectStyle: "regular", tintColor: "#ff0000", isInteractive: true });
    // The app's own scheme, so the glass matches the screen under it.
    expect(glass.props.colorScheme).toBe(dark ? "dark" : "light");
    expect(screen.getByText("on glass")).toBeTruthy();
  });

  it("is the solid fill with Reduce Transparency on", async () => {
    jest.spyOn(AccessibilityInfo, "isReduceTransparencyEnabled").mockResolvedValue(true);
    await render(<Glass fill="#123456" testID="face" />);
    await settle();
    expect(screen.queryByTestId("glass")).toBeNull();
    expect(screen.getByTestId("face")).toHaveStyle({ backgroundColor: "#123456" });
  });

  it("is the solid fill where the system has no Liquid Glass", async () => {
    mockAvailable = false;
    await render(<Glass fill="#123456" testID="face" />);
    await settle();
    expect(screen.queryByTestId("glass")).toBeNull();
  });
});

describe("controls on glass", () => {
  it("keep their role and name, and press", async () => {
    const back = jest.fn();
    const start = jest.fn();
    await render(
      <>
        <IconButton icon="arrow-left01" label="Back" onPress={back} />
        <Fab icon="add01" label="New session" onPress={start} />
      </>,
    );
    await settle();
    expect(screen.getAllByTestId("glass")).toHaveLength(2);
    await fireEvent.press(screen.getByRole("button", { name: "Back" }));
    await fireEvent.press(screen.getByRole("button", { name: "New session" }));
    expect(back).toHaveBeenCalled();
    expect(start).toHaveBeenCalled();
  });
});
