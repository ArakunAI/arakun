// The protocol's types: what the phone page and the Expo app call in e2e.js
// and relay.js. e2e.d.ts and relay.d.ts give the two modules these types.

export interface Machine {
  label: string;
  name: string;
  pub: string;
  [k: string]: unknown;
}

export type MachinesResult = { list: Machine[] } | { signedOut: true } | { blocked: true; reason: string | null };
export type ActResult = { ok: boolean; status?: number } | { signedOut: true };

export interface AccountMe {
  [k: string]: unknown;
}

export type BootResult = { screen: string; [k: string]: unknown };

export type TapRoute = { go: "stay" | "open" | "list" } | { go: "pick"; machine: Machine };

/** Opens the socket to the computer `label` on the relay, as the page named `page`. */
export type Dial = (label: string, page: string) => WebSocket;

export interface RelayHandlers {
  onopen: (info: object) => void;
  onmessage: (msg: any) => void;
  [k: string]: ((...args: any[]) => void) | undefined;
}

export interface RelayLink {
  send(obj: unknown): void;
  fetch(path: string, init?: { method?: string; body?: unknown }): Promise<Response>;
  close(): void;
  readonly ready: boolean;
}

export interface RelayApi {
  detect(): Promise<unknown>;
  boot(): Promise<BootResult>;
  machines(): Promise<MachinesResult>;
  forgetMachine(label: string): Promise<ActResult>;
  removeQuestion(name: string): string;
  sessions(): Promise<{ list: unknown[] } | { signedOut: true }>;
  signOutSession(id: string): Promise<ActResult>;
  signedInRows(list: unknown[], esc: (s: unknown) => string, ago: (unix: number) => string): string[];
  accountHost(): string;
  unreachable(): string;
  loggedOut(status: number): boolean;
  signOutFailed(): string;
  tapRoute(screen: string, account: unknown, picked: boolean, last: string | null): TapRoute;
  tapSentence(): string;
  sentence(reason: string, message?: string): string;
  forgetOldPairing(): void;
  noticeLink(url: string): string | null;
  pushNote(machines: Machine[], current: string): string;
  noticeElsewhere(): string;
  noticeOutcome(pending: string, msg: { type?: string; id?: string } | null): "elsewhere" | "opened" | "unrelated";
  scoped(key: string, label: string | null): string;
  forgetAccountState(storage: Storage): void;
  open(machine: Pick<Machine, "label" | "pub">, handlers: RelayHandlers, dial?: Dial): RelayLink;
  /** Joins the `{part}` pieces of one message; null until its last piece. */
  joiner(): (part: { body?: string; more?: boolean }) => unknown;
}

export interface E2eSession {
  seal(plain: Uint8Array | string): Promise<Uint8Array>;
  open(payload: Uint8Array): Promise<Uint8Array>;
}

export interface E2eHandshake {
  hello: Uint8Array<ArrayBuffer>;
  finish(reply: Uint8Array, label: string, channel: number): Promise<E2eSession>;
}

export interface E2eApi {
  readonly VERSION: number;
  readonly HELLO: number;
  readonly DATA: number;
  readonly CONTROL: number;
  begin(): Promise<E2eHandshake>;
  /** A computer's label: base32 of the hash of its public key. */
  labelOf(pub: Uint8Array): Promise<string>;
  /** What the computer signs: the label, the channel and both sides' keys and nonces. */
  transcript(label: string, channel: number, ePhone: Uint8Array, ePc: Uint8Array, noncePhone: Uint8Array, noncePc: Uint8Array): Uint8Array;
  /** The computer's hello, checked against the label and its signature; throws when it does not hold. */
  verifyPc(
    hello: unknown,
    label: string,
    channel: number,
    ePhone: Uint8Array,
    noncePhone: Uint8Array,
  ): Promise<{ pub: Uint8Array; e: Uint8Array; nonce: Uint8Array; arakun: string }>;
  deriveKeys(shared: Uint8Array, noncePhone: Uint8Array, noncePc: Uint8Array): Promise<{ phoneToPc: Uint8Array; pcToPhone: Uint8Array }>;
  sessionFromKeys(sealRaw: Uint8Array, openRaw: Uint8Array): Promise<E2eSession>;
  helloLabel(reply: Uint8Array): Promise<string>;
  encodeFrame(type: number, payload: Uint8Array): Uint8Array<ArrayBuffer>;
  decodeFrame(bytes: Uint8Array): { type: number; payload: Uint8Array } | null;
  b64url(bytes: Uint8Array): string;
  fromB64url(s: string): Uint8Array | null;
  utf8(s: string): Uint8Array;
  text(bytes: Uint8Array): string;
}
