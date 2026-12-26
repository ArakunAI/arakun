import { act, fireEvent, render, screen } from "@testing-library/react-native";

import { toast as libToast } from "../lib/toast";
import { Toaster, toast } from "./toast";

describe("Toaster", () => {
  it("shows a button for what can be done about it, which does it once pressed", async () => {
    const undo = jest.fn();
    await render(<Toaster />);
    await act(async () => toast("Archived", { label: "Undo", onPress: undo }));
    await fireEvent.press(screen.getByRole("button", { name: "Undo" }));
    expect(undo).toHaveBeenCalledTimes(1);
    // The next line has no button of the last one.
    await act(async () => toast("Copied"));
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("shows a line from the kit and one from the shared code in src/lib", async () => {
    await render(<Toaster />);
    await act(async () => toast("Copied"));
    expect(screen.getByText("Copied")).toBeTruthy();
    // As places.ts says it when the quick sheet can't start.
    await act(async () => libToast("Not connected. Try again once it reconnects."));
    expect(screen.getByText("Not connected. Try again once it reconnects.")).toBeTruthy();
  });
});
