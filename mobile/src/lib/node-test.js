// node:test's `test(name, fn(t))` on Jest, for the protocol tests that came
// from phone/test: the `t.mock` calls they use, undone after each test.
/* global __dirname, it, jest */
import { join } from "node:path";

// Jest runs a test in a sandbox of its own, but Response comes from Node, so
// what its json() parses has Node's Object prototype and never strictly equals
// a value the test wrote. Parsed here, it is the test's own.
Response.prototype.json = async function json() {
  return JSON.parse(await this.text());
};

/** Where core/src/phone writes the vectors every side is checked against. */
export const VECTORS = join(__dirname, "..", "..", "..", "phone", "test", "vectors");

export function test(name, fn) {
  it(name, async () => {
    const t = {
      mock: {
        method: (object, key, impl) => jest.spyOn(object, key).mockImplementation(impl),
        restoreAll: () => jest.restoreAllMocks(),
        timers: {
          // Only the clocks node:test fakes, so awaits still resume.
          enable: () => jest.useFakeTimers({ doNotFake: ["nextTick", "queueMicrotask", "setImmediate", "clearImmediate", "hrtime", "performance"] }),
          tick: (ms) => jest.advanceTimersByTime(ms),
        },
      },
    };
    try {
      await fn(t);
    } finally {
      jest.restoreAllMocks();
      jest.useRealTimers();
    }
  });
}
