/** @jest-environment ./src/lib/page-environment.js */
import { openLater } from "./openLater.web";

describe("a page whose address comes later, in a browser", () => {
  const tab = { opener: {} as unknown, close: jest.fn(), location: { replace: jest.fn() } };
  beforeEach(() => {
    jest.clearAllMocks();
    window.open = jest.fn(() => tab) as unknown as typeof window.open;
  });

  it("opens the tab at once and sends it on, with no way back into this page", async () => {
    await openLater(async () => {
      expect(window.open).toHaveBeenCalledWith("", "_blank");
      expect(tab.opener).toBeNull();
      return "https://a.example/";
    });
    expect(tab.location.replace).toHaveBeenCalledWith("https://a.example/");
    expect(tab.close).not.toHaveBeenCalled();
  });

  it("closes the tab when there is no address", async () => {
    await openLater(async () => null);
    expect(tab.close).toHaveBeenCalled();
    expect(tab.location.replace).not.toHaveBeenCalled();
  });
});
