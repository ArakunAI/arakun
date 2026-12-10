import { fit, LONGEST_SIDE } from "./pickShots";

describe("the size a photo is sent at", () => {
  it("draws the longest side no larger than the page does", () => {
    expect(fit(4032, 3024)).toEqual({ width: LONGEST_SIDE });
    expect(fit(3024, 4032)).toEqual({ height: LONGEST_SIDE });
    expect(fit(2000, 2000)).toEqual({ width: LONGEST_SIDE });
  });

  it("leaves a small one as it is", () => {
    expect(fit(1568, 900)).toBeNull();
    expect(fit(640, 480)).toBeNull();
  });
});
