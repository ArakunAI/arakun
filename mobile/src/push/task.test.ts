import * as Notifications from "expo-notifications";
import * as TaskManager from "expo-task-manager";

import { NOTICE_TASK, sealedOf } from "./task.android";

const mockAnswer = jest.fn();
jest.mock("expo-task-manager", () => ({ defineTask: jest.fn() }));
jest.mock("./notices", () => ({ ...jest.requireActual("./notices"), answer: (r: unknown) => mockAnswer(r) }));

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

describe("a button pressed with the app in the background", () => {
  const task = (TaskManager.defineTask as jest.Mock).mock.calls.find(([name]) => name === NOTICE_TASK)![1];
  const data = {
    session: "s1",
    kind: "input",
    ask: { type: "permission", tool_call_id: "t1", options: [{ id: "yes", name: "Allow", kind: "allow_once" }, { id: "no", name: "Deny", kind: "reject_once" }] },
  };
  const press = (actionIdentifier: string) => task({ data: { actionIdentifier, notification: { request: { identifier: "n1", content: { data } } } }, error: null });

  beforeEach(() => mockAnswer.mockClear());

  it("answers one that doesn't let the agent go ahead", async () => {
    await press("option:no");
    expect(mockAnswer).toHaveBeenCalledTimes(1);
  });

  it("leaves Allow to the app, which it opened, so the phone is unlocked first", async () => {
    await press("option:yes");
    expect(mockAnswer).not.toHaveBeenCalled();
  });

  it("leaves a tap to the app too", async () => {
    await press(Notifications.DEFAULT_ACTION_IDENTIFIER);
    expect(mockAnswer).not.toHaveBeenCalled();
  });
});
