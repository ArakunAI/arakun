import { enterMeans } from "./enter";

describe("Enter in a message box", () => {
  it("sends, and with Ctrl or ⌘ sends now", () => {
    expect(enterMeans({ key: "Enter" })).toBe("send");
    expect(enterMeans({ key: "Enter", ctrlKey: true })).toBe("now");
    expect(enterMeans({ key: "Enter", metaKey: true })).toBe("now");
  });

  it("adds a line with Shift, and leaves other keys alone", () => {
    expect(enterMeans({ key: "Enter", shiftKey: true })).toBeNull();
    expect(enterMeans({ key: "a", metaKey: true })).toBeNull();
  });

  it("does not send the Enter that ends a word of an input method", () => {
    expect(enterMeans({ key: "Enter", isComposing: true })).toBeNull();
    expect(enterMeans({ key: "Enter", keyCode: 229 })).toBeNull();
  });
});
