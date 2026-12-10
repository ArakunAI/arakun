import { fireEvent, render, screen } from "@testing-library/react-native";
import { Alert, Linking } from "react-native";

import { lastToast } from "../ui";
import { PairOnNetwork } from "./PairOnNetwork";
import { RELAY_LINK_SENTENCE } from "./pairing";

const scan = (data: string) => screen.getByTestId("camera").props.onBarcodeScanned({ type: "qr", data });

describe("pairing on this network", () => {
  beforeEach(() => jest.restoreAllMocks());

  it("asks before it opens a scanned computer's page in the browser", async () => {
    const ask = jest.spyOn(Alert, "alert");
    const open = jest.spyOn(Linking, "openURL").mockResolvedValue(undefined);
    const onClose = jest.fn();
    await render(<PairOnNetwork open onClose={onClose} />);
    scan("http://192.168.1.20:7777/?p=123456");
    expect(ask).toHaveBeenCalledTimes(1);
    expect(ask.mock.calls[0][1]).toContain("192.168.1.20");
    // The camera keeps seeing the code: it is not asked about again.
    scan("http://192.168.1.20:7777/?p=123456");
    expect(ask).toHaveBeenCalledTimes(1);
    const yes = ask.mock.calls[0][2]!.find((b) => b.text === "Open")!;
    yes.onPress!();
    expect(open).toHaveBeenCalledWith("http://192.168.1.20:7777/?p=123456");
  });

  it("says a relay link is no longer used, and asks nothing", async () => {
    const ask = jest.spyOn(Alert, "alert");
    const onClose = jest.fn();
    await render(<PairOnNetwork open onClose={onClose} />);
    scan("https://ab12.relay.arakun.ai/#p=123456&s=secret");
    expect(ask).not.toHaveBeenCalled();
    expect(lastToast()).toBe(RELAY_LINK_SENTENCE);
    expect(onClose).toHaveBeenCalled();
  });

  it("takes a pasted link too", async () => {
    const ask = jest.spyOn(Alert, "alert");
    await render(<PairOnNetwork open onClose={jest.fn()} />);
    expect(screen.getByRole("button", { name: "Open" })).toBeDisabled();
    await fireEvent.changeText(screen.getByLabelText("Pairing link"), "https://mbp.tail1234.ts.net/?p=1");
    await fireEvent.press(screen.getByRole("button", { name: "Open" }));
    expect(ask).toHaveBeenCalledTimes(1);
  });
});
