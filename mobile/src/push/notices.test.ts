import * as Notifications from "expo-notifications";

import { allows, noticeData, startNotices } from "./notices";

const N = Notifications as jest.Mocked<typeof Notifications>;

const response = (data: unknown, actionIdentifier = Notifications.DEFAULT_ACTION_IDENTIFIER) =>
  ({ actionIdentifier, notification: { request: { identifier: "n1", content: { data } } } }) as unknown as Notifications.NotificationResponse;

beforeEach(() => jest.clearAllMocks());

describe("a notice once shown", () => {
  it("opens its session on a tap, and goes", () => {
    const open = jest.fn();
    startNotices(open);
    const listener = N.addNotificationResponseReceivedListener.mock.calls[0][0];
    listener(response({ session: "s1", kind: "done" }));
    expect(open).toHaveBeenCalledWith(expect.objectContaining({ session: "s1" }));
    expect(N.dismissNotificationAsync).toHaveBeenCalledWith("n1");
  });

  it("opens the cloud environment it is about", () => {
    const open = jest.fn();
    startNotices(open);
    N.addNotificationResponseReceivedListener.mock.calls[0][0](response({ environment: "abcdefghijklmnop", kind: "keychain" }));
    expect(open).toHaveBeenCalledWith(expect.objectContaining({ environment: "abcdefghijklmnop" }));
  });

  it("opens the automation whose run failed", () => {
    const open = jest.fn();
    startNotices(open);
    N.addNotificationResponseReceivedListener.mock.calls[0][0](response({ automation: "7", computer: "abc123", kind: "error" }));
    expect(open).toHaveBeenCalledWith(expect.objectContaining({ automation: "7", computer: "abc123" }));
  });

  it("opens the session of the tap that launched the app", () => {
    N.getLastNotificationResponse.mockReturnValueOnce(response({ session: "s2", kind: "input" }));
    const open = jest.fn();
    startNotices(open);
    expect(open).toHaveBeenCalledWith(expect.objectContaining({ session: "s2" }));
    expect(N.clearLastNotificationResponse).toHaveBeenCalled();
  });

  it("stays quiet for what has no session, such as Android's sealed push", async () => {
    startNotices(jest.fn());
    const { handleNotification } = N.setNotificationHandler.mock.calls[0][0]!;
    const shown = (data: unknown) => handleNotification({ request: { content: { data } } } as unknown as Notifications.Notification);
    expect(await shown({ e: "sealed" })).toMatchObject({ shouldShowBanner: false, shouldShowList: false });
    expect(await shown({ session: "s1", kind: "done" })).toMatchObject({ shouldShowBanner: true, shouldPlaySound: true });
  });

  it("reads what a notice carries", () => {
    expect(noticeData({ session: "s1", kind: "input", ask: { type: "question" } })).toEqual({ session: "s1", kind: "input", ask: { type: "question" }, said: undefined });
    expect(noticeData({ e: "x" })).toBeNull();
    expect(noticeData(null)).toBeNull();
    expect(noticeData({ environment: "abcdefghijklmnop", kind: "keychain" })).toMatchObject({ session: "", environment: "abcdefghijklmnop", kind: "keychain" });
  });
});

describe("buttons that let the agent go ahead", () => {
  const permission = {
    session: "s1",
    kind: "input",
    ask: {
      type: "permission",
      tool_call_id: "t1",
      options: [
        { id: "yes", name: "Allow", kind: "allow_once" },
        { id: "no", name: "Deny", kind: "reject_once" },
      ],
    },
  };

  it("are the ones that allow, which need the phone unlocked", () => {
    expect(allows(response(permission, "option:yes"))).toBe(true);
    expect(allows(response(permission, "option:no"))).toBe(false);
    expect(allows(response({ session: "s1", kind: "input", ask: { type: "question", tool_call_id: "t2", choices: ["A"] } }, "choice:0"))).toBe(false);
    expect(allows(response({ session: "s1", kind: "done" }, "option:yes"))).toBe(false);
  });
});
