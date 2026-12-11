// The page's questions (ask.web.ts) go through the browser's own dialogs,
// since react-native-web's Alert shows nothing.
import { ask } from "./ask.web";

const confirmMock = jest.fn();
const alertMock = jest.fn();

beforeEach(() => {
  Object.assign(window, { confirm: confirmMock, alert: alertMock });
});
afterEach(() => jest.resetAllMocks());

describe("a question on the page", () => {
  const buttons = (act: jest.Mock, cancel: jest.Mock) => [
    { text: "Cancel", style: "cancel" as const, onPress: cancel },
    { text: "Remove", style: "destructive" as const, onPress: act },
  ];

  it("does the action once the person says OK", () => {
    const act = jest.fn();
    const cancel = jest.fn();
    confirmMock.mockReturnValue(true);
    ask("Remove studio?", "It comes back when it connects.", buttons(act, cancel));
    expect(confirmMock).toHaveBeenCalledWith("Remove studio?\n\nIt comes back when it connects.");
    expect(act).toHaveBeenCalled();
    expect(cancel).not.toHaveBeenCalled();
  });

  it("does nothing but cancel when the person says no", () => {
    const act = jest.fn();
    const cancel = jest.fn();
    confirmMock.mockReturnValue(false);
    ask("Remove studio?", undefined, buttons(act, cancel));
    expect(confirmMock).toHaveBeenCalledWith("Remove studio?");
    expect(act).not.toHaveBeenCalled();
    expect(cancel).toHaveBeenCalled();
  });

  it("is a plain notice without an action", () => {
    ask("Saved", "It is on the computer now.");
    expect(alertMock).toHaveBeenCalledWith("Saved\n\nIt is on the computer now.");
    expect(confirmMock).not.toHaveBeenCalled();
  });
});
