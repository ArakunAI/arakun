// Which server served the page (way.web.ts): on the computer's own server, a
// pairing code in the address is traded first, once, and a code that did not
// work is said on the pairing screen.
import { pair } from "../lib/pair";
import { detectWay, setPairMessage, takePairCode } from "../lib/start";
import { findWay } from "./way.web";

jest.mock("../lib/start", () => ({ detectWay: jest.fn(), retryStart: jest.fn(), setPairMessage: jest.fn(), takePairCode: jest.fn() }));
jest.mock("../lib/pair", () => ({ pair: jest.fn() }));

const detect = detectWay as jest.Mock;
const take = takePairCode as jest.Mock;
const trade = pair as jest.Mock;

afterEach(() => jest.clearAllMocks());

describe("the way in on the page", () => {
  it("is the account host's, or a host that moved or did not answer, as the page found it", async () => {
    for (const w of ["account", "update", "unreachable"]) {
      detect.mockResolvedValueOnce(w);
      expect(await findWay()).toBe(w);
    }
    expect(take).not.toHaveBeenCalled();
  });

  it("trades the code from the address once on the computer's own server", async () => {
    detect.mockResolvedValue("local");
    take.mockReturnValue({ code: "123456", key: "abcdefghijklmnop" });
    trade.mockResolvedValue({ ok: false, error: "That code is wrong or has expired." });
    expect(await findWay()).toBe("local");
    expect(await findWay()).toBe("local");
    expect(trade).toHaveBeenCalledTimes(1);
    expect(trade).toHaveBeenCalledWith("123456", "abcdefghijklmnop");
    expect(setPairMessage).toHaveBeenCalledWith("That code is wrong or has expired.");
  });
});
