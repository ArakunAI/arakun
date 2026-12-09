// The account's session on this device, and the one way it is written:
// through `store`. Signing in keeps it, signing out and the account's 401
// forget it, so no other place ever holds it.
import { AccountClient, AccountError, SessionToken, type SignedIn } from "./client";

/** Where the session is kept: the Keychain or the Keystore (store.ts); tests pass their own. */
export interface SessionStore {
  load(): Promise<string | null>;
  /** Keeps `value`, or forgets the session when it is null. Whether it worked. */
  save(value: string | null): Promise<boolean>;
}

/** What the account said about a session the relay turned down. */
export type SessionCheck = "stands" | "over" | "unknown";

export class AccountSession {
  #token: SessionToken | null;

  private constructor(
    readonly client: AccountClient,
    private readonly store: SessionStore,
    token: SessionToken | null,
  ) {
    this.#token = token;
  }

  static async open(client: AccountClient, store: SessionStore): Promise<AccountSession> {
    const kept = await store.load();
    return new AccountSession(client, store, kept ? new SessionToken(kept) : null);
  }

  get token(): SessionToken | null {
    return this.#token;
  }

  get signedIn(): boolean {
    return this.#token !== null;
  }

  async signInWithGitHub(githubToken: string, name: string, kind: string): Promise<SignedIn> {
    return this.#keep(await this.client.signInWithGitHub(githubToken, name, kind));
  }

  async signInWithEmail(email: string, code: string, name: string, kind: string): Promise<SignedIn> {
    return this.#keep(await this.client.signInWithEmail(email, code, name, kind));
  }

  /** A session that cannot be kept is ended on the server, since nobody would hold it. */
  async #keep(signed: SignedIn): Promise<SignedIn> {
    if (!(await this.store.save(signed.session.value))) {
      await this.client.logout(signed.session).catch(() => {});
      throw new AccountError("refused", "could not keep the sign-in on this device");
    }
    this.#token = signed.session;
    return signed;
  }

  /** One account call with the session. The account's 401 forgets it here. */
  async call<T>(body: (client: AccountClient, token: SessionToken) => Promise<T>): Promise<T> {
    const token = this.#token;
    if (!token) throw new AccountError("signedOut");
    try {
      return await body(this.client, token);
    } catch (e) {
      if (e instanceof AccountError && e.kind === "signedOut" && this.#token === token) await this.forget();
      throw e;
    }
  }

  /**
   * Whether the session still stands, asked of the account when the relay
   * turned it down at its socket. The relay's word alone never ends a
   * session: a header lost on the way to it would read the same.
   */
  async stillStands(): Promise<SessionCheck> {
    try {
      await this.call((c, t) => c.me(t));
      return "stands";
    } catch (e) {
      return e instanceof AccountError && e.kind === "signedOut" ? "over" : "unknown";
    }
  }

  /**
   * Signs this device out: forgotten here at once, then ended on the server.
   * Whether the server heard it; a 401 counts, as the session is over there too.
   */
  signOut(): Promise<boolean> {
    const token = this.#token;
    if (!token) return Promise.resolve(true);
    const forgotten = this.forget();
    return (async () => {
      await forgotten;
      try {
        await this.client.logout(token);
        return true;
      } catch (e) {
        return e instanceof AccountError && e.kind === "signedOut";
      }
    })();
  }

  /** Forgets the session here only. */
  async forget(): Promise<void> {
    this.#token = null;
    await this.store.save(null);
  }
}
