// The account's session on this device: the one place it is kept, and when it
// is forgotten. As AccountSession in ios/ArakunKit/Sources/ArakunKit/Account.swift.
import { AccountClient, AccountError, type Request } from "./client";
import { ACCOUNT_HOST } from "./host";
import { AccountSession, type SessionStore } from "./session";

const signInBody = JSON.stringify({ session: "s3cret", session_id: "a1", github_id: 7, login: "octocat" });

/** A store in memory, which can be told to fail. */
function memoryStore(value: string | null = null, works = true): SessionStore & { value: string | null } {
  return {
    value,
    async load() {
      return this.value;
    },
    async save(v) {
      if (!works) return false;
      this.value = v;
      return true;
    },
  };
}

/** A host that answers each path from `routes`: [status, body]. */
function host(routes: Record<string, [number, string]>) {
  const asked: Request[] = [];
  const client = new AccountClient(ACCOUNT_HOST, async (r) => {
    asked.push(r);
    const [status, text] = routes[new URL(r.url).pathname] ?? [404, ""];
    return { status, text };
  });
  return { asked, client };
}

describe("the session on this device", () => {
  it("is read from the store when the app opens", async () => {
    const session = await AccountSession.open(host({}).client, memoryStore("kept"));
    expect(session.token?.value).toBe("kept");
    expect(session.signedIn).toBe(true);
  });

  it("is kept once the sign-in succeeds", async () => {
    const store = memoryStore();
    const session = await AccountSession.open(host({ "/auth/github": [200, signInBody] }).client, store);
    const signed = await session.signInWithGitHub("gho_x", "p", "ios");
    expect(signed.login).toBe("octocat");
    expect(store.value).toBe("s3cret");
    expect(session.token?.value).toBe("s3cret");
  });

  it("is ended on the server when it cannot be kept, since nobody would hold it", async () => {
    const h = host({ "/auth/email/verify": [200, signInBody], "/auth/logout": [204, ""] });
    const session = await AccountSession.open(h.client, memoryStore(null, false));
    await expect(session.signInWithEmail("a@b.c", "123456", "p", "ios")).rejects.toThrow("could not keep the sign-in on this device");
    expect(session.token).toBeNull();
    expect(h.asked.map((r) => new URL(r.url).pathname)).toEqual(["/auth/email/verify", "/auth/logout"]);
    expect(h.asked[1].headers.Authorization).toBe("Bearer s3cret");
  });

  it("is forgotten on the account's 401, and only then", async () => {
    const store = memoryStore("kept");
    const over = await AccountSession.open(host({ "/me": [401, ""] }).client, store);
    await expect(over.call((c, t) => c.me(t))).rejects.toMatchObject({ kind: "signedOut" });
    expect(over.token).toBeNull();
    expect(store.value).toBeNull();

    const kept = memoryStore("kept");
    const busy = await AccountSession.open(host({ "/me": [503, ""] }).client, kept);
    await expect(busy.call((c, t) => c.me(t))).rejects.toMatchObject({ kind: "refused" });
    expect(kept.value).toBe("kept");
  });

  it("asks nothing without a session", async () => {
    const h = host({});
    const session = await AccountSession.open(h.client, memoryStore());
    await expect(session.call((c, t) => c.me(t))).rejects.toEqual(new AccountError("signedOut"));
    expect(h.asked).toEqual([]);
  });

  it("asks the account whether it still stands when the relay turned it down", async () => {
    const stands = await AccountSession.open(host({ "/me": [200, JSON.stringify({ login: "x" })] }).client, memoryStore("kept"));
    expect(await stands.stillStands()).toBe("stands");
    const over = await AccountSession.open(host({ "/me": [401, ""] }).client, memoryStore("kept"));
    expect(await over.stillStands()).toBe("over");
    const offline = await AccountSession.open(
      new AccountClient(ACCOUNT_HOST, async () => {
        throw new TypeError("offline");
      }),
      memoryStore("kept"),
    );
    expect(await offline.stillStands()).toBe("unknown");
    expect(offline.token?.value).toBe("kept");
  });

  it("signs out here at once, then tells the server", async () => {
    const store = memoryStore("kept");
    const h = host({ "/auth/logout": [204, ""] });
    const session = await AccountSession.open(h.client, store);
    const heard = session.signOut();
    expect(session.token).toBeNull();
    expect(await heard).toBe(true);
    expect(store.value).toBeNull();
    expect(h.asked[0].headers.Authorization).toBe("Bearer kept");
  });

  it("counts a 401 on sign-out as heard, and no answer as not", async () => {
    const gone = await AccountSession.open(host({ "/auth/logout": [401, ""] }).client, memoryStore("kept"));
    expect(await gone.signOut()).toBe(true);
    const offline = await AccountSession.open(
      new AccountClient(ACCOUNT_HOST, async () => {
        throw new TypeError("offline");
      }),
      memoryStore("kept"),
    );
    expect(await offline.signOut()).toBe(false);
    expect(offline.token).toBeNull();
  });
});
