import vectors from "../../test/vectors/refusal.json";
import { refused } from "./supports";

// The same samples core's refusal is checked against (`phone::kinds`).
describe("a computer that is too old", () => {
  it("names the request it refuses, a new one and an old one", () => {
    expect(refused(vectors.named)).toBe("teleport");
    expect(refused(vectors.words)).toBe("teleport");
  });

  it("refuses nothing in any other message", () => {
    for (const other of vectors.others) expect(refused(other)).toBeUndefined();
  });
});
