import { pairingText } from "./pairing";

describe("a pairing link opened from elsewhere", () => {
  it("is a relay link from before sign-in", () => {
    expect(pairingText("https://ab12.relay.arakun.ai/#p=123456&s=secret")).toEqual({ k: "relay" });
  });

  it("is the computer's own page, to open in the browser", () => {
    expect(pairingText(" http://192.168.1.20:7777/?p=123456 ")).toEqual({ k: "direct", url: "http://192.168.1.20:7777/?p=123456", host: "192.168.1.20" });
    expect(pairingText("https://mbp.tail1234.ts.net/?p=1")).toMatchObject({ k: "direct", host: "mbp.tail1234.ts.net" });
  });

  it("is nothing else", () => {
    expect(pairingText("http://192.168.1.20:7777/")).toEqual({ k: "unknown" });
    expect(pairingText("javascript:alert(1)?p=1")).toEqual({ k: "unknown" });
    expect(pairingText("not a link")).toEqual({ k: "unknown" });
    expect(pairingText("https://x/#p=1")).toEqual({ k: "unknown" });
  });
});
