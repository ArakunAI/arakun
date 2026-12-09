// The session in the Keychain or the Keystore: on this device only, and a
// failure says so instead of throwing.
import * as SecureStore from "expo-secure-store";

import { secureSessionStore } from "./store";

jest.mock("expo-secure-store", () => ({
  AFTER_FIRST_UNLOCK_THIS_DEVICE_ONLY: 7,
  getItemAsync: jest.fn(),
  setItemAsync: jest.fn(),
  deleteItemAsync: jest.fn(),
}));

const store = SecureStore as jest.Mocked<typeof SecureStore>;
const options = { keychainService: "com.arakun.app.account", keychainAccessible: 7 };

afterEach(() => jest.resetAllMocks());

describe("the session store", () => {
  it("keeps the session after the first unlock, on this device only", async () => {
    expect(await secureSessionStore.save("s3cret")).toBe(true);
    expect(store.setItemAsync).toHaveBeenCalledWith("session", "s3cret", options);
    store.getItemAsync.mockResolvedValue("s3cret");
    expect(await secureSessionStore.load()).toBe("s3cret");
    expect(store.getItemAsync).toHaveBeenCalledWith("session", options);
  });

  it("deletes the session when told to forget it", async () => {
    expect(await secureSessionStore.save(null)).toBe(true);
    expect(store.deleteItemAsync).toHaveBeenCalledWith("session", options);
  });

  it("says when the Keychain would not take it, and reads nothing it cannot", async () => {
    store.setItemAsync.mockRejectedValue(new Error("errSecInteractionNotAllowed"));
    expect(await secureSessionStore.save("s3cret")).toBe(false);
    store.getItemAsync.mockRejectedValue(new Error("locked"));
    expect(await secureSessionStore.load()).toBeNull();
  });
});
