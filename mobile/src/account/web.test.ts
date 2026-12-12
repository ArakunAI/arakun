/**
 * @jest-environment ./src/lib/page-environment.js
 */
// The page's account (the .web files): its session is the account host's
// HttpOnly cookie, so requests go to its own origin only, without the native
// app's header, and whether it is signed in is asked of the host.
import { act, renderHook } from "@testing-library/react-native";

import { AccountClient, SessionToken } from "./client";
import { overNetwork } from "./network.web";
import { AccountSession } from "./session";
import { COOKIE_SESSION, PICKED_KEY, pickedComputerStore, secureSessionStore } from "./store.web";
import { useSignIn } from "./useSignIn.web";

const fetchMock = jest.fn();
const realFetch = global.fetch;

beforeEach(() => {
  global.fetch = fetchMock as unknown as typeof fetch;
  localStorage.clear();
});
afterEach(() => {
  fetchMock.mockReset();
  global.fetch = realFetch;
});

const answer = (status: number, body: unknown = {}) => new Response(JSON.stringify(body), { status });

describe("the page's requests", () => {
  it("send the cookie, not the client's placeholder header", async () => {
    fetchMock.mockResolvedValue(answer(200, { login: "ada" }));
    const client = new AccountClient(location.origin, overNetwork);
    await client.me(new SessionToken(COOKIE_SESSION));
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe(`${location.origin}/me`);
    expect(init.credentials).toBe("same-origin");
    expect(init.headers.Authorization).toBeUndefined();
  });

  it("go nowhere but the page's own server", async () => {
    await expect(overNetwork({ url: "https://evil.example/me", method: "GET", headers: {}, redirect: "error", credentials: "omit", cache: "no-store" })).rejects.toThrow(
      "not this page's server",
    );
    expect(fetchMock).not.toHaveBeenCalled();
  });
});

describe("the page's session", () => {
  it("is signed in while the host knows the cookie", async () => {
    fetchMock.mockResolvedValue(answer(200));
    expect(await secureSessionStore.load()).toBe(COOKIE_SESSION);
    fetchMock.mockResolvedValue(answer(401));
    expect(await secureSessionStore.load()).toBeNull();
  });

  it("stays signed in when the host does not answer, so the screens say so", async () => {
    fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
    expect(await secureSessionStore.load()).toBe(COOKIE_SESSION);
  });

  it("keeps the computer picked in the browser", async () => {
    expect(await pickedComputerStore.save('{"label":"a"}')).toBe(true);
    expect(localStorage.getItem(PICKED_KEY)).toBe('{"label":"a"}');
    expect(await pickedComputerStore.load()).toBe('{"label":"a"}');
    await pickedComputerStore.save(null);
    expect(await pickedComputerStore.load()).toBeNull();
  });
});

describe("signing in on the page", () => {
  const session = () => AccountSession.open(new AccountClient(location.origin, overNetwork), { load: async () => null, save: async () => true });

  it("says when GitHub's sign-in came back failed, and drops it from the address", async () => {
    history.replaceState(null, "", "/?sign_in=failed");
    const s = await session();
    const { result } = await renderHook(() => useSignIn(s, () => {}));
    expect(result.current.error).toBe("Sign-in with GitHub did not work. Try again.");
    expect(location.search).toBe("");
  });

  it("mails a code, then trades it for the cookie on the host", async () => {
    history.replaceState(null, "", "/");
    const s = await session();
    const { result } = await renderHook(() => useSignIn(s, () => {}));
    fetchMock.mockResolvedValueOnce(new Response(null, { status: 204 }));
    await act(() => result.current.mail(" ada@example.com "));
    expect(result.current.step).toEqual({ k: "mailed", address: "ada@example.com", busy: false });
    expect(fetchMock.mock.calls[0][0]).toBe(`${location.origin}/auth/email`);

    fetchMock.mockResolvedValueOnce(answer(400, { error: "wrong code" }));
    await act(() => result.current.verify("123 456"));
    const [url, init] = fetchMock.mock.calls[1];
    expect(url).toBe("/auth/email/web");
    expect(JSON.parse(init.body)).toEqual({ email: "ada@example.com", code: "123456" });
    expect(result.current.error).toBe("Wrong code.");
    expect(result.current.step).toEqual({ k: "mailed", address: "ada@example.com", busy: false });
  });
});
