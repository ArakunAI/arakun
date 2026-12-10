import { sealedOf } from "./task.android";

jest.mock("expo-task-manager", () => ({ defineTask: jest.fn() }));

describe("the sealed notice in a Firebase data message", () => {
  it("is its `e`, as Firebase gives the fields or as one JSON string", () => {
    expect(sealedOf({ e: "abc" })).toBe("abc");
    expect(sealedOf({ dataString: JSON.stringify({ e: "abc" }) })).toBe("abc");
  });

  it("is none in anything else", () => {
    expect(sealedOf(undefined)).toBeNull();
    expect(sealedOf({ title: "hi" })).toBeNull();
    expect(sealedOf({ dataString: "not json" })).toBeNull();
    expect(sealedOf({ e: 3 })).toBeNull();
  });
});
