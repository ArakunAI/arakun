import * as Haptics from "expo-haptics";

import { feel } from "./haptics";

describe("touch feedback", () => {
  beforeEach(() => jest.clearAllMocks());

  it("is the system's success and error for what went through and what did not", () => {
    feel("success");
    feel("error");
    expect(jest.mocked(Haptics.notificationAsync).mock.calls).toEqual([[Haptics.NotificationFeedbackType.Success], [Haptics.NotificationFeedbackType.Error]]);
    expect(Haptics.impactAsync).not.toHaveBeenCalled();
  });

  it("is one light tap for a plain act, and a soft one for a sheet about to close", () => {
    feel("light");
    feel("soft");
    expect(jest.mocked(Haptics.impactAsync).mock.calls).toEqual([[Haptics.ImpactFeedbackStyle.Light], [Haptics.ImpactFeedbackStyle.Soft]]);
  });

  it("says nothing when the phone cannot", async () => {
    jest.mocked(Haptics.impactAsync).mockRejectedValueOnce(new Error("no motor"));
    expect(() => feel("light")).not.toThrow();
    // The refusal is swallowed, not left as an unhandled rejection.
    await new Promise((r) => setTimeout(r, 0));
  });

  it("does nothing on the web", () => {
    // The page's file, which a test on a phone's platform does not get by its plain name.
    const { feel: feelOnTheWeb } = jest.requireActual<typeof import("./haptics.web")>("./haptics.web");
    feelOnTheWeb("success");
    expect(Haptics.notificationAsync).not.toHaveBeenCalled();
  });
});
