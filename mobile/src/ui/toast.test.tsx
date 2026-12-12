import { act, render, screen } from "@testing-library/react-native";

import { toast as libToast } from "../lib/toast";
import { Toaster, toast } from "./toast";

describe("Toaster", () => {
  it("shows a line from the kit and one from the shared code in src/lib", async () => {
    await render(<Toaster />);
    await act(async () => toast("Copied"));
    expect(screen.getByText("Copied")).toBeTruthy();
    // As places.ts says it when the quick sheet can't start.
    await act(async () => libToast("Not connected. Try again once it reconnects."));
    expect(screen.getByText("Not connected. Try again once it reconnects.")).toBeTruthy();
  });
});
