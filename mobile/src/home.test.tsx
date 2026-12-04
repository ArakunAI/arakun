import { render, screen } from "@testing-library/react-native";

import Home from "./app/index";

// Not under app/: expo-router makes a route of every file there.
describe("the home route", () => {
  it("shows the app's name as a heading", async () => {
    await render(<Home />);
    expect(screen.getByRole("header", { name: "Arakun" })).toBeTruthy();
  });
});
