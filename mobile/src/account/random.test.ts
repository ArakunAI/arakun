// Random bytes on an engine without `crypto.getRandomValues` (Hermes) come
// from expo-crypto; one that has its own keeps it.
jest.mock("expo-crypto", () => ({ getRandomValues: jest.fn((a: Uint8Array) => a.fill(7)) }));

const g = globalThis as { crypto?: unknown };

describe("random bytes", () => {
  const before = Object.getOwnPropertyDescriptor(globalThis, "crypto");
  afterEach(() => {
    if (before) Object.defineProperty(globalThis, "crypto", before);
    jest.resetModules();
  });

  it("come from the system where the engine has none", () => {
    Object.defineProperty(globalThis, "crypto", { value: undefined, configurable: true, writable: true });
    jest.isolateModules(() => jest.requireActual("./random"));
    expect((g.crypto as Crypto).getRandomValues(new Uint8Array(3))).toEqual(new Uint8Array([7, 7, 7]));
  });

  it("are the engine's own where it has them", () => {
    const own = jest.fn((a: Uint8Array) => a);
    Object.defineProperty(globalThis, "crypto", { value: { getRandomValues: own }, configurable: true, writable: true });
    jest.isolateModules(() => jest.requireActual("./random"));
    (g.crypto as Crypto).getRandomValues(new Uint8Array(1));
    expect(own).toHaveBeenCalled();
  });
});
