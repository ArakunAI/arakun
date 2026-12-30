// The account client, as core/src/cloud.rs is the desktop's: GitHub's device
// flow or a code mailed to the address, then the account host, which turns
// either into a session, and the account's routes. The session goes in a
// header, never in an address, and only to the host that gave it.
import type { Access, Checkpoints, CloudGiven, CloudKeychain, CloudMachine, Hosts, Knock, Usage } from "../lib/cloud";
import { GITHUB_REQUIRED, GITHUB_TEXT, knockAnswer } from "../lib/cloud";
import type { Entry } from "../lib/keychain/contents";
import type { Answer, Save } from "../lib/keychain/keychain";
import { accountBase } from "./base";
import { ACCOUNT_HOST, carriesSessions, GITHUB_CLIENT_ID, sameServer } from "./host";

/** The account's session. Printed or turned into JSON, it shows nothing of its value. */
export class SessionToken {
  readonly #value: string;

  constructor(value: string) {
    this.#value = value;
  }

  get value(): string {
    return this.#value;
  }

  toString(): string {
    return "SessionToken(hidden)";
  }

  toJSON(): string {
    return this.toString();
  }

  get bearer(): string {
    return `Bearer ${this.#value}`;
  }
}

/** What failed, as the person reads it in `message`. */
export class AccountError extends Error {
  constructor(
    readonly kind: "signedOut" | "blocked" | "unreachable" | "refused" | "cancelled",
    readonly detail = "",
  ) {
    super(sentence(kind, detail));
    this.name = "AccountError";
  }
}

function sentence(kind: AccountError["kind"], detail: string): string {
  switch (kind) {
    case "signedOut":
      return "The sign-in is no longer valid.";
    case "blocked":
      return `This GitHub account is blocked from the relay.${detail ? ` ${detail}` : ""}`;
    case "unreachable":
      return `Could not reach the server (${detail}).`;
    case "refused":
      return detail ? `The server answered: ${detail.replace(/\.$/, "")}.` : "The server refused the request.";
    case "cancelled":
      return "The sign-in was cancelled.";
  }
}

const unreadable = () => new AccountError("refused", "an answer that could not be read");

/** One request, as `Send` gets it: everything that goes on the wire. */
export interface Request {
  url: string;
  method: string;
  headers: Record<string, string>;
  body?: string;
  redirect: "error";
  credentials: "omit";
  cache: "no-store";
  /** How long to wait for the answer, in milliseconds; 30 seconds when left out. */
  wait?: number;
}

/** How long a call that starts, stops or copies an environment may take. core/src/cloud.rs has the same. */
const CLOUD_WAIT = 5 * 60_000;

/** Does the HTTP, so tests can answer in its place. Throws when there is no answer. */
export type Send = (r: Request) => Promise<{ status: number; text: string }>;

export interface SignedIn {
  session: SessionToken;
  sessionId: string;
  githubId: number;
  login: string;
}

export interface Me {
  github_id: number;
  login: string;
  flags: string[];
  plan: string;
  notices: { id: string; [k: string]: unknown }[];
}

export interface DeviceCode {
  userCode: string;
  verificationUri: string;
  deviceCode: string;
  /** Seconds between polls. */
  interval: number;
  expiresIn: number;
}

/** One answer to a poll of GitHub's token endpoint: a token or an error code. */
export interface TokenAnswer {
  access_token?: string;
  error?: string;
  error_description?: string;
  /** With `slow_down`, the interval GitHub wants from now on, in seconds. */
  interval?: number;
}

/** What to do after a poll: ask again after `wait` seconds, or it ended. */
export type Poll = { wait: number } | { token: string } | { expired: true } | { denied: true } | { failed: string };

/** The next step from GitHub's answer, polling every `interval` seconds so far. */
export function nextPoll(answer: TokenAnswer, interval: number): Poll {
  if (answer.access_token) return { token: answer.access_token };
  switch (answer.error) {
    case "authorization_pending":
      return { wait: interval };
    // GitHub adds 5 s on each slow_down and says the new total; take
    // whichever is longer, so we never poll faster than it asks.
    case "slow_down":
      return { wait: Math.max(interval + 5, answer.interval ?? 0) };
    case "expired_token":
      return { expired: true };
    case "access_denied":
      return { denied: true };
    case undefined:
      return { failed: "GitHub sent neither a token nor an error." };
    default:
      return { failed: answer.error_description || `GitHub answered ${answer.error}.` };
  }
}

function parse(text: string): Record<string, unknown> | null {
  try {
    const v: unknown = JSON.parse(text);
    return v && typeof v === "object" ? (v as Record<string, unknown>) : null;
  } catch {
    return null;
  }
}

/** GitHub's own trouble leaves the code valid: ask again at the same pace. */
export function pollAnswer(status: number, text: string, interval: number): Poll {
  if (status >= 500) return { wait: interval };
  const answer = parse(text) as TokenAnswer | null;
  if (answer && (status === 200 || answer.error !== undefined)) return nextPoll(answer, interval);
  // A 200 that is not JSON (a proxy's page, say) is not an answer.
  if (status === 200) throw unreadable();
  throw new AccountError("refused", githubError(status, text));
}

/** GitHub's errors are `{"error": "...", "error_description": "..."}`. */
function githubError(status: number, text: string): string {
  const obj = parse(text);
  return (obj?.error_description as string) || (obj?.error as string) || `HTTP ${status}`;
}

/** The server's errors are `{"error": "..."}`; a blocked account's also carries the operator's `reason`. */
function refusal(status: number, text: string): AccountError {
  const obj = parse(text);
  const said = typeof obj?.error === "string" ? obj.error : "";
  if (status === 401) return new AccountError("signedOut");
  if (status === 403 && said === "blocked") return new AccountError("blocked", typeof obj?.reason === "string" ? obj.reason : "");
  if (status === 429) return new AccountError("refused", "too many requests; try again in a minute");
  return new AccountError("refused", said || `HTTP ${status}`);
}

/** An email sign-in's 401 is a wrong code, not a stale session, and its 429 says which limit was hit. */
function emailRefusal(status: number, text: string): AccountError {
  const said = parse(text)?.error;
  if (typeof said === "string" && said && [400, 401, 429, 502, 503].includes(status)) return new AccountError("refused", said);
  if (status === 401) return new AccountError("refused", "the code is wrong or has run out; ask for a new one");
  return refusal(status, text);
}

/** A label or id from the server, to put in a path: anything that could reach another route is refused unsent. */
function pathPart(part: string): string {
  if (!/^[A-Za-z0-9_-]{1,128}$/.test(part)) throw new AccountError("refused", `"${part}" is not a valid name`);
  return part;
}

/** The server takes 1 to 100 characters, and its own name when there is none. */
function withName(fields: Record<string, string>, name: string): Record<string, string> {
  const trimmed = name.trim();
  return trimmed ? { ...fields, name: trimmed.slice(0, 100) } : fields;
}

function formEncoded(form: Record<string, string>): string {
  return Object.keys(form)
    .sort()
    .map((k) => `${k}=${encodeURIComponent(form[k]).replace(/[!'()*]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`)}`)
    .join("&");
}

const DEVICE_CODE_URL = "https://github.com/login/device/code";
const TOKEN_URL = "https://github.com/login/oauth/access_token";
const DEVICE_GRANT = "urn:ietf:params:oauth:grant-type:device_code";
/** The service keeps the account's primary address, so it can reach people about their account. */
const SCOPE = "user:email";
const EXPIRED = "the code ran out before it was entered on GitHub";

/** Time for `waitForToken`, in seconds, and whether the person cancelled. */
export interface Clock {
  sleep(seconds: number): Promise<void>;
  now(): number;
  cancelled(): boolean;
}

/** Where the person enters the code. */
export const GITHUB_DEVICE_PAGE = "https://github.com/login/device";

const WIRE = { redirect: "error", credentials: "omit", cache: "no-store" } as const;

/** Calls to the account host at `base`, and to GitHub. */
export class AccountClient {
  readonly base: string;
  readonly #send: Send;

  constructor(base: string = accountBase(), send?: Send) {
    this.base = base.replace(/\/$/, "");
    // Loaded at the first request, so code that never goes on the network (tests) needs no native module.
    this.#send = send ?? ((r) => import("./network").then((m) => m.overNetwork(r)));
  }

  // ---- GitHub's device flow -------------------------------------------------

  /** The OAuth App to ask GitHub with: the desktop's for the default host, else what the host names. */
  async clientId(): Promise<string> {
    if (sameServer(this.base, ACCOUNT_HOST)) return GITHUB_CLIENT_ID;
    const config = await this.#json<{ github_client_id?: string }>("GET", "/auth/config");
    if (!config.github_client_id) throw new AccountError("refused", "sign-in is not set up on this server");
    return config.github_client_id;
  }

  /** Asks GitHub for a code the person enters at `verificationUri`. */
  async startDeviceFlow(clientId: string): Promise<DeviceCode> {
    const { status, text } = await this.#github(DEVICE_CODE_URL, { client_id: clientId, scope: SCOPE });
    if (status !== 200) throw new AccountError("refused", githubError(status, text));
    const w = parse(text);
    if (!w || typeof w.device_code !== "string" || typeof w.user_code !== "string" || typeof w.verification_uri !== "string") throw unreadable();
    return {
      userCode: w.user_code,
      verificationUri: w.verification_uri,
      deviceCode: w.device_code,
      // A zero interval would poll as fast as the loop can.
      interval: Math.max(Number(w.interval ?? 5) || 0, 1),
      expiresIn: Number(w.expires_in) || 0,
    };
  }

  /** One poll of GitHub's token endpoint, polling every `interval` seconds so far. */
  async pollOnce(clientId: string, deviceCode: string, interval: number): Promise<Poll> {
    const { status, text } = await this.#github(TOKEN_URL, { client_id: clientId, device_code: deviceCode, grant_type: DEVICE_GRANT });
    return pollAnswer(status, text, interval);
  }

  /**
   * Polls until GitHub gives a token, the code runs out, or the person
   * cancels. Waits first: the person needs time to enter the code anyway.
   * `clock` is the real one in the app; tests pass one that only moves when
   * it sleeps.
   */
  async waitForToken(clientId: string, code: DeviceCode, clock: Clock): Promise<string> {
    let pace = code.interval;
    const deadline = clock.now() + code.expiresIn;
    for (;;) {
      await clock.sleep(pace);
      if (clock.cancelled()) throw new AccountError("cancelled");
      if (clock.now() >= deadline) throw new AccountError("refused", EXPIRED);
      let polled: Poll;
      try {
        polled = await this.pollOnce(clientId, code.deviceCode, pace);
      } catch (e) {
        // The phone lost its network for a moment: the code is still good.
        if (e instanceof AccountError && e.kind === "unreachable") continue;
        throw e;
      }
      if (clock.cancelled()) throw new AccountError("cancelled");
      if ("wait" in polled) pace = polled.wait;
      else if ("token" in polled) return polled.token;
      else if ("expired" in polled) throw new AccountError("refused", EXPIRED);
      else if ("denied" in polled) throw new AccountError("refused", "the sign-in was turned down on GitHub");
      else throw new AccountError("refused", polled.failed);
    }
  }

  // ---- the account host -----------------------------------------------------

  /** Trades GitHub's token for a session; `name` and `kind` say what device it is on. */
  async signInWithGitHub(githubToken: string, name: string, kind: string): Promise<SignedIn> {
    try {
      return signedIn(await this.#json("POST", "/auth/github", { body: withName({ access_token: githubToken, kind }, name) }));
    } catch (e) {
      // No session yet, so a 401 is about GitHub's token, not a stale sign-in.
      if (e instanceof AccountError && e.kind === "signedOut") throw new AccountError("refused", "GitHub did not accept the sign-in. Try again.");
      throw e;
    }
  }

  /** Asks for a six-digit code mailed to `email`. The answer is the same whether it has an account or not. */
  async sendEmailCode(email: string): Promise<void> {
    const { status, text } = await this.#call("POST", "/auth/email", { body: { email: email.trim() } });
    if (status < 200 || status > 299) throw emailRefusal(status, text);
  }

  /** Trades the mailed code for a session, as `signInWithGitHub` does GitHub's token. */
  async signInWithEmail(email: string, code: string, name: string, kind: string): Promise<SignedIn> {
    // People copy the code with a space in the middle; the server drops it too.
    const fields = withName({ email: email.trim(), code: code.replace(/\s/g, ""), kind }, name);
    const { status, text } = await this.#call("POST", "/auth/email/verify", { body: fields });
    if (status < 200 || status > 299) throw emailRefusal(status, text);
    return signedIn(decode(status, text));
  }

  me(session: SessionToken): Promise<Me> {
    return this.#json("GET", "/me", { session });
  }

  machines(session: SessionToken): Promise<unknown[]> {
    return this.#json("GET", "/machines", { session });
  }

  /** Takes a computer off the account. One already gone counts as removed. */
  async removeMachine(session: SessionToken, label: string): Promise<void> {
    // A label is 16 base32 letters; anything else could reach another route.
    if (!/^[a-z2-7]{16}$/.test(label)) throw new AccountError("refused", `"${label}" is not a computer's label`);
    const { status, text } = await this.#call("DELETE", `/machines/${label}`, { session });
    if (status !== 404 && (status < 200 || status > 299)) throw refusal(status, text);
  }

  sessions(session: SessionToken): Promise<unknown[]> {
    return this.#json("GET", "/sessions", { session });
  }

  async signOutSession(session: SessionToken, id: string): Promise<void> {
    await this.#act("DELETE", `/sessions/${pathPart(id)}`, session);
  }

  async logout(session: SessionToken): Promise<void> {
    await this.#act("POST", "/auth/logout", session);
  }

  /** The account host sends its own notices of these kinds to this phone. */
  async takeNotices(session: SessionToken, subscription: { endpoint: string; keys: { p256dh: string; auth: string }; kinds: string[] }): Promise<void> {
    const { status, text } = await this.#call("PUT", "/push/subscription", { session, body: subscription });
    if (status < 200 || status > 299) throw refusal(status, text);
  }

  async stopNotices(session: SessionToken): Promise<void> {
    await this.#act("DELETE", "/push/subscription", session);
  }

  // ---- the keychain ---------------------------------------------------------
  // Sealed by the devices (src/lib/keychain): nothing here can read it.

  keychain(session: SessionToken): Promise<Answer> {
    return this.#json("GET", "/keychain", { session });
  }

  /** False when it was not made on the newest keychain. */
  async saveKeychain(session: SessionToken, save: Save): Promise<boolean> {
    const { status, text } = await this.#call("PUT", "/keychain", { session, body: save });
    if (status === 409) return false;
    if (status < 200 || status > 299) throw refusal(status, text);
    return true;
  }

  async deleteKeychain(session: SessionToken): Promise<void> {
    await this.#act("DELETE", "/keychain", session);
  }

  async joinKeychain(session: SessionToken, sig_pub: string, enc_pub: string, name: string): Promise<void> {
    await this.#json("POST", "/keychain/devices", { session, body: { sig_pub, enc_pub, name } });
  }

  /** Takes back a request to join. One that is gone already is fine. */
  async withdrawKeychainDevice(session: SessionToken, id: string): Promise<void> {
    const { status, text } = await this.#call("DELETE", `/keychain/devices/${pathPart(id)}`, { session });
    if (status !== 404 && (status < 200 || status > 299)) throw refusal(status, text);
  }

  /** What `label` has from the keychain, or null from a service without keychains. */
  cloudKeychain(session: SessionToken, label: string): Promise<CloudKeychain | null> {
    return this.#cloudGet(`/cloud/machines/${pathPart(label)}/keychain`, session);
  }

  /** Gives `label` these secrets, in place of those it had. The first ones need it awake. */
  async giveCloudKeychain(session: SessionToken, label: string, secrets: readonly Entry[]): Promise<CloudGiven> {
    const body = { secrets: secrets.map(({ name, variable, hosts, value }) => ({ name, variable, hosts, value })) };
    const failed = "Could not unlock it. Try again.";
    const { keychain, placeholders = {} } = await this.#cloudSend<{ keychain: CloudKeychain; placeholders?: Record<string, string> }>("PUT", `/cloud/machines/${pathPart(label)}/keychain`, session, failed, body);
    return { ...keychain, placeholders };
  }

  /** Takes every secret back from `label`, also from the sessions that run there. */
  lockCloudKeychain(session: SessionToken, label: string): Promise<CloudKeychain> {
    return this.#cloudSend("DELETE", `/cloud/machines/${pathPart(label)}/keychain`, session, "Could not lock it. Try again.");
  }

  // ---- cloud environments ---------------------------------------------------
  // What the page asks in src/lib/cloud.ts. No access, or none set up on this
  // host, is nothing to show; a refusal says the service's own reason.

  cloudAccess(session: SessionToken): Promise<Access | null> {
    return this.#cloudGet("/cloud/access", session);
  }

  cloudMachines(session: SessionToken): Promise<CloudMachine[] | null> {
    return this.#cloudGet("/cloud/machines", session);
  }

  cloudUsage(session: SessionToken): Promise<Usage | null> {
    return this.#cloudGet("/cloud/usage", session);
  }

  /** Asks for access, with an optional reason, agreeing to the version of the terms the service named. */
  askCloudAccess(session: SessionToken, reason: string, terms?: string): Promise<Access> {
    const body = { ...(reason ? { reason } : {}), ...(terms ? { terms } : {}) };
    return this.#cloudSend("POST", "/cloud/access", session, "Could not ask. Try again.", body);
  }

  /** Makes another environment and starts it; the service names it. */
  makeCloudMachine(session: SessionToken): Promise<CloudMachine> {
    return this.#cloudSend("POST", "/cloud/machines", session, "Could not make the cloud environment. Try again.", {});
  }

  /** How long one task may run on `label`, in minutes, or null for no limit. */
  setRunLimit(session: SessionToken, label: string, minutes: number | null): Promise<CloudMachine> {
    return this.#cloudSend("PUT", `/cloud/machines/${pathPart(label)}/run-limit`, session, "Could not change it. Try again.", { minutes });
  }

  /** What `label` runs on from its next start. */
  setCloudSize(session: SessionToken, label: string, size: string): Promise<CloudMachine> {
    return this.#cloudSend("PUT", `/cloud/machines/${pathPart(label)}/size`, session, "Could not change it. Try again.", { size });
  }

  async cloudAction(session: SessionToken, label: string, action: "wake" | "sleep" | "remove"): Promise<void> {
    const path = `/cloud/machines/${pathPart(label)}`;
    if (action === "remove") await this.#cloudSend("DELETE", path, session, "Could not remove it. Try again.");
    else await this.#cloudSend("POST", `${path}/${action}`, session, action === "wake" ? "Could not wake it. Try again." : "Could not stop it. Try again.", undefined, CLOUD_WAIT);
  }

  /** The checkpoints of `label`, or null from a service that has none. */
  cloudCheckpoints(session: SessionToken, label: string): Promise<Checkpoints | null> {
    return this.#cloudGet(`/cloud/machines/${pathPart(label)}/checkpoints`, session);
  }

  /** Keeps the files of `label` as they are now. One that is awake copies them first, which can take minutes. */
  async saveCheckpoint(session: SessionToken, label: string, name: string): Promise<void> {
    await this.#cloudSend("POST", `/cloud/machines/${pathPart(label)}/checkpoints`, session, "Could not save the checkpoint. Try again.", { name }, CLOUD_WAIT);
  }

  /** Gives `label` the files of one of its checkpoints. It sleeps afterwards, until it is woken. */
  async restoreCheckpoint(session: SessionToken, label: string, id: string): Promise<void> {
    await this.#cloudSend("POST", `/cloud/machines/${pathPart(label)}/checkpoints/${pathPart(id)}/restore`, session, "Could not restore the checkpoint. Try again.", undefined, CLOUD_WAIT);
  }

  async removeCheckpoint(session: SessionToken, label: string, id: string): Promise<void> {
    await this.#cloudSend("DELETE", `/cloud/machines/${pathPart(label)}/checkpoints/${pathPart(id)}`, session, "Could not remove the checkpoint. Try again.");
  }

  /** Makes another environment that starts with the files of a checkpoint of `label`. */
  forkCheckpoint(session: SessionToken, label: string, checkpoint: string): Promise<CloudMachine> {
    return this.#cloudSend("POST", "/cloud/machines", session, "Could not make the cloud environment. Try again.", { from: { label, checkpoint } });
  }

  /** The hosts `label` may reach, or null from a service without the list. */
  cloudHosts(session: SessionToken, label: string): Promise<Hosts | null> {
    return this.#cloudGet(`/cloud/machines/${pathPart(label)}/allowed-hosts`, session);
  }

  /** Limits `label` to `hosts` and the ones that always work, or lets it reach any with null. */
  setCloudHosts(session: SessionToken, label: string, hosts: string[] | null): Promise<Hosts> {
    return this.#cloudSend("PUT", `/cloud/machines/${pathPart(label)}/allowed-hosts`, session, "Could not change it. Try again.", { hosts });
  }

  /** A link to the web server on `port` of `label`. It opens once, within a minute. */
  async cloudPreview(session: SessionToken, label: string, port: number): Promise<string> {
    const failed = "Could not open the preview. Try again.";
    const { url } = await this.#cloudSend<{ url?: unknown }>("POST", `/cloud/machines/${pathPart(label)}/preview`, session, failed, { port });
    // It is handed to a browser: nothing but a web page may come of it.
    if (typeof url !== "string" || !/^https?:/.test(url) || !carriesSessions(url)) throw new Error(failed);
    return url;
  }

  /** Wakes `label` for a task the person starts on it; never throws. */
  async knock(session: SessionToken, label: string): Promise<Knock> {
    if (!/^[a-z2-7]{16}$/.test(label)) return { none: true };
    try {
      const { status, text } = await this.#call("POST", `/cloud/machines/${label}/wake`, { session });
      return knockAnswer(status, parse(text));
    } catch {
      // No answer in time (network.ts gives up after 30 seconds), or none at all.
      return { failed: true };
    }
  }

  async #cloudGet<T>(path: string, session: SessionToken): Promise<T | null> {
    const { status, text } = await this.#call("GET", path, { session });
    if (status === 401) throw new AccountError("signedOut");
    // 404: a service from before the route, or an environment that is gone.
    if (status === 403 || status === 404 || status === 503) return null;
    return decode(status, text) as T;
  }

  async #cloudSend<T>(method: string, path: string, session: SessionToken, fallback: string, body?: object, wait?: number): Promise<T> {
    const { status, text } = await this.#call(method, path, { session, body, wait });
    if (status === 401) throw new AccountError("signedOut");
    if (status < 200 || status > 299) {
      const said = parse(text)?.error;
      throw new Error(said === GITHUB_REQUIRED ? GITHUB_TEXT : typeof said === "string" && said ? said : fallback);
    }
    return (parse(text) ?? undefined) as T;
  }

  // ---- the wire -------------------------------------------------------------

  async #json<T>(method: string, path: string, opts: { session?: SessionToken; body?: object } = {}): Promise<T> {
    const { status, text } = await this.#call(method, path, opts);
    return decode(status, text) as T;
  }

  async #act(method: string, path: string, session: SessionToken): Promise<void> {
    const { status, text } = await this.#call(method, path, { session });
    if (status < 200 || status > 299) throw refusal(status, text);
  }

  /** One request to the account host. Plain http only to this machine: the session and GitHub's token go in it. */
  #call(method: string, path: string, opts: { session?: SessionToken; body?: object; wait?: number }) {
    if (!carriesSessions(this.base)) throw new AccountError("refused", `${this.base} must start with https:// (http:// only for localhost)`);
    const headers: Record<string, string> = { Accept: "application/json" };
    if (opts.session) headers.Authorization = opts.session.bearer;
    let body: string | undefined;
    if (opts.body) {
      headers["Content-Type"] = "application/json";
      body = JSON.stringify(opts.body);
    }
    return this.#run({ url: this.base + path, method, headers, body, wait: opts.wait, ...WIRE });
  }

  /** A form post to GitHub, which answers JSON when asked to. */
  #github(url: string, form: Record<string, string>) {
    const headers = { Accept: "application/json", "Content-Type": "application/x-www-form-urlencoded" };
    return this.#run({ url, method: "POST", headers, body: formEncoded(form), ...WIRE });
  }

  async #run(r: Request) {
    try {
      return await this.#send(r);
    } catch (e) {
      throw new AccountError("unreachable", e instanceof Error ? e.message : String(e));
    }
  }
}

function decode(status: number, text: string): unknown {
  if (status < 200 || status > 299) throw refusal(status, text);
  const v = parse(text);
  if (v === null) throw unreadable();
  return v;
}

function signedIn(v: unknown): SignedIn {
  const o = v as Record<string, unknown>;
  if (typeof o.session !== "string" || typeof o.session_id !== "string" || typeof o.github_id !== "number" || typeof o.login !== "string") throw unreadable();
  return { session: new SessionToken(o.session), sessionId: o.session_id, githubId: o.github_id, login: o.login };
}
