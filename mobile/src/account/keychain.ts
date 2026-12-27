// The account's keychain as the screens see it: what this phone can open of
// it now, and the one way to change it. src/lib/keychain does the work. While
// the app is open it also gives the person's cloud environments what they
// lack, which needs a device that can open the keychain.
import { useCallback, useEffect, useSyncExternalStore } from "react";
import { AppState } from "react-native";

import type { CloudKeychain, CloudMachine } from "../lib/cloud";
import { applied, type Change, type Draft, forCloud, trusts } from "../lib/keychain/contents";
import { type Home, Keychain, Problem, type State } from "../lib/keychain/keychain";
import { changedFor, differs, due, print, takes } from "../lib/keychain/unlock";
import { useAccount } from "./AccountProvider";
import { AccountError } from "./client";
import type { AccountSession } from "./session";
import { keychainHome } from "./store";
import { device } from "./useSignIn";

export interface View {
  /** Null until the first answer. It stays while a later read fails. */
  state: State | null;
  /** Why the last read failed. */
  error: string;
  /** It failed because the account's server could not be reached. */
  offline: boolean;
  /** A recovery code the person has not said they kept. `removed` names the device it was made without. */
  code: { code: string; removed?: string } | null;
  /** Why an environment did not get its secrets, by its label. */
  failed: Record<string, string>;
  /** The environments being changed now. */
  giving: readonly string[];
}

/** What a person asks for on an environment's page. */
/** `give` tries again what failed. */
export type Act = "unlock" | "give" | "lock" | { takeBack: string } | { giveBack: string };

const why = (e: unknown) => (e instanceof Error ? e.message : String(e));
const phoneName = () => device().name || "Phone";

export class PhoneKeychain {
  #view: View = { state: null, error: "", offline: false, code: null, failed: {}, giving: [] };
  #heard = new Set<() => void>();
  #keychain: Promise<Keychain> | null = null;
  /** Counts the changes, so a slower read from before one is dropped. */
  #turn = 0;
  /** Environments that have what they got before a change made here. */
  #stale = new Set<string>();
  /** What an environment last got from here, and when by the service's clock. */
  #gave = new Map<string, { at: number; what: string }>();
  /** The work under way on an environment. */
  #works = new Map<string, Promise<unknown>>();

  constructor(
    readonly session: AccountSession,
    private readonly home: (account: number) => Home,
    /** An environment changed: the lists are read again. */
    private readonly environmentChanged: () => void,
    private readonly signedOut: () => void,
  ) {}

  get view(): View {
    return this.#view;
  }

  subscribe = (heard: () => void): (() => void) => {
    this.#heard.add(heard);
    return () => void this.#heard.delete(heard);
  };

  #put(part: Partial<View>): void {
    this.#view = { ...this.#view, ...part };
    for (const heard of this.#heard) heard();
  }

  #open(): Promise<Keychain> {
    const { session } = this;
    this.#keychain ??= session.call((c, t) => c.me(t)).then((me) => {
      const service = {
        read: () => session.call((c, t) => c.keychain(t)),
        save: (save: Parameters<Keychain["service"]["save"]>[0]) => session.call((c, t) => c.saveKeychain(t, save)),
        delete: () => session.call((c, t) => c.deleteKeychain(t)),
        join: (sig: string, enc: string, name: string) => session.call((c, t) => c.joinKeychain(t, sig, enc, name)),
        withdraw: (id: string) => session.call((c, t) => c.withdrawKeychainDevice(t, id)),
      };
      return new Keychain(me.github_id, service, this.home(me.github_id));
    });
    // Asked again next time when the account did not answer.
    this.#keychain.catch(() => (this.#keychain = null));
    return this.#keychain;
  }

  /** Reads it again. */
  async refresh(): Promise<void> {
    const turn = this.#turn;
    try {
      const state = await (await this.#open()).state();
      if (turn === this.#turn) this.#put({ state, error: "", offline: false });
    } catch (e) {
      if (turn !== this.#turn) return;
      if (e instanceof AccountError && e.kind === "signedOut") return this.signedOut();
      this.#put({ error: why(e), offline: e instanceof AccountError && e.kind === "unreachable" });
    }
  }

  /** Runs `act`, then shows how the keychain is after it, also when it failed: another device may be why. */
  async #run<T>(act: (k: Keychain) => Promise<T>): Promise<T> {
    this.#turn++;
    try {
      return await act(await this.#open());
    } finally {
      this.#turn++;
      await this.refresh();
    }
  }

  make = () => this.#run((k) => k.make(phoneName())).then((code) => this.#put({ code: { code } }));
  askToJoin = () => this.#run((k) => k.askToJoin(phoneName()));
  numbersMatch = (numbers: readonly string[]) => this.#run((k) => k.numbersMatch(numbers));
  recover = (code: string) => this.#run((k) => k.recover(code, phoneName()));
  approve = (id: string) => this.#run((k) => k.approve(id));
  decline = (id: string) => this.#run((k) => k.decline(id));
  newRecoveryCode = () => this.#run((k) => k.newRecoveryCode()).then((code) => this.#put({ code: { code } }));
  removeDevice = (id: string, name: string) => this.#run((k) => k.removeDevice(id)).then((code) => this.#put({ code: { code, removed: name } }));
  codeKept = () => this.#put({ code: null });

  /** Makes `change`, then gives the environments it is about what they have now. True when it wrote over another device's change. */
  async change(change: Change): Promise<boolean> {
    const before = this.#view.state;
    const clash = await this.#run((k) => k.change(change));
    const after = this.#view.state;
    if (before?.k === "open" && after?.k === "open") {
      for (const label of changedFor(before.contents, after.contents)) this.#stale.add(label);
      if (this.#stale.size) void this.keepUp();
    }
    return clash;
  }

  /**
   * Saves the secrets of one card, all or none, and returns what the agent
   * that waits gets for each: its value, or its placeholder in the cloud
   * environment `label`. After an error the same drafts can be saved again.
   */
  async saveFor(drafts: Draft[], label: string | null): Promise<{ answers: string[]; clash: boolean }> {
    const { state } = this.#view;
    if (label !== null) {
      // Told before it is saved, where that is known already.
      if (state?.k !== "open" || !trusts(state.contents, label)) throw new Problem("notOpen");
      const next = forCloud(applied(state.contents, { saveAll: drafts }, 0).contents, label);
      if (!drafts.every((d) => next.some((s) => s.id === d.id))) throw new Problem("notThere");
    }
    const clash = await this.change({ saveAll: drafts });
    return { clash, answers: label === null ? drafts.map((d) => d.value!.trim()) : await this.placeholders(drafts.map((d) => d.id), label) };
  }

  /** Gives the environment `label` its secrets, and returns what an agent there has in place of each of `ids`. */
  async placeholders(ids: readonly string[], label: string): Promise<string[]> {
    // One after the other: two at once make a new secret two placeholders, and only the last one works.
    while (this.#view.giving.includes(label)) await this.#works.get(label);
    let answers: (string | undefined)[] = [];
    const given = await this.#at(label, async () => {
      const { secrets, placeholders } = await this.#hand(label);
      answers = ids.map((id) => placeholders[secrets.find((s) => s.id === id)?.variable ?? ""]);
    });
    if (!given) throw new Error(this.#view.failed[label]);
    if (!answers.every((a) => a !== undefined)) throw new Problem("notGiven");
    return answers;
  }

  /** Deletes it for every device, after taking the secrets back from every environment. */
  async delete(): Promise<void> {
    const machines = (await this.session.call((c, t) => c.cloudMachines(t))) ?? [];
    for (const m of machines) {
      // One left out would keep its secrets.
      if (m.keychain === "unlocked") await this.session.call((c, t) => c.lockCloudKeychain(t, m.label));
    }
    await this.#run((k) => k.delete());
    this.environmentChanged();
  }

  /** Whether this phone has opened the keychain before, so there is something to give. */
  async opened(): Promise<boolean> {
    try {
      return await (await this.#open()).opened();
    } catch {
      return false;
    }
  }

  /** Gives each of the person's environments that is due its secrets, without asking. */
  async keepUp(): Promise<void> {
    if (!(await this.opened())) return;
    let machines: CloudMachine[];
    try {
      machines = (await this.session.call((c, t) => c.cloudMachines(t))) ?? [];
    } catch {
      // Tried again at the next round.
      return;
    }
    if (!machines.some((m) => takes(m) && (m.keychain === "locked" || this.#stale.has(m.label)))) return;
    await this.refresh();
    const { state, error } = this.#view;
    if (state?.k !== "open" || error) return;
    for (const m of machines) if (due(state.contents, m, this.#stale.has(m.label))) await this.#give(m);
  }

  /** The page of `m` read what it has: it gets what the keychain has for it, if that is something else. */
  async compare(m: CloudMachine, has: CloudKeychain): Promise<void> {
    const { state } = this.#view;
    // A locked one gets them from `keepUp`.
    if (state?.k !== "open" || has.state !== "unlocked" || !due(state.contents, m, true)) return;
    const secrets = forCloud(state.contents, m.label);
    const gave = this.#gave.get(m.label);
    const at = has.at ?? 0;
    // What it has is what this phone gave it, or was read before that.
    if (gave && (at < gave.at || (at === gave.at && gave.what === print(secrets)))) return;
    if (!differs(has, secrets)) return;
    await this.#give(m);
  }

  async #give(m: CloudMachine): Promise<boolean> {
    const { label } = m;
    if (this.#view.giving.includes(label)) return false;
    return this.#at(label, async () => void (await this.#hand(label)));
  }

  async #hand(label: string) {
    // Read again first, so a phone that was behind does not give back what another device took away.
    const state = await (await this.#open()).state();
    if (state.k !== "open" || !trusts(state.contents, label)) throw new Problem("notOpen");
    const secrets = forCloud(state.contents, label);
    const { at, placeholders } = await this.session.call((c, t) => c.giveCloudKeychain(t, label, secrets));
    this.#gave.set(label, { at: at ?? 0, what: print(secrets) });
    this.#stale.delete(label);
    return { secrets, placeholders };
  }

  /** Runs `work` on the environment `label` and says on its page why it failed. */
  #at(label: string, work: () => Promise<void>): Promise<boolean> {
    const run = this.#tell(label, work);
    this.#works.set(label, run);
    return run;
  }

  async #tell(label: string, work: () => Promise<void>): Promise<boolean> {
    const { [label]: _, ...failed } = this.#view.failed;
    this.#put({ giving: [...this.#view.giving, label], failed });
    try {
      await work();
      return true;
    } catch (e) {
      this.#put({ failed: { ...this.#view.failed, [label]: why(e) } });
      return false;
    } finally {
      this.#put({ giving: this.#view.giving.filter((l) => l !== label) });
      this.environmentChanged();
    }
  }

  /** Does what the person asked for on the page of `m`. */
  async act(m: CloudMachine, act: Act): Promise<boolean> {
    const { label } = m;
    if (act === "give") return this.#give(m);
    if (act === "lock") {
      return this.#at(label, async () => {
        try {
          // First, so no other device unlocks it again meanwhile.
          await this.#run((k) => k.change({ distrust: label }));
        } catch (e) {
          // A phone that cannot open the keychain can still take back.
          if (!(e instanceof Problem && e.kind === "notOpen")) throw e;
        }
        await this.session.call((c, t) => c.lockCloudKeychain(t, label));
      });
    }
    const change: Change = act === "unlock" ? { trust: label } : "takeBack" in act ? { takeBack: { id: act.takeBack, label } } : { giveBack: { id: act.giveBack, label } };
    const done = await this.#at(label, async () => void (await this.#run((k) => k.change(change))));
    return done && (!takes(m) || this.#give(m));
  }

  /** The person made `label` here: it gets its secrets by itself. Or removed it: nothing names it any more. */
  async environment(label: string, made: boolean): Promise<void> {
    await this.refresh();
    const { state } = this.#view;
    if (state?.k !== "open") return;
    await this.change(made ? { trust: label } : { forget: label }).catch(() => {});
  }
}

const kept = new WeakMap<AccountSession, PhoneKeychain>();
const watching = new Set<() => void>();

/** Calls `read` after every change to an environment's secrets. */
export function onEnvironmentKeychain(read: () => void): () => void {
  watching.add(read);
  return () => void watching.delete(read);
}

/** The keychain of who is signed in, or null when nobody is. One for all screens. */
export function usePhoneKeychain(): PhoneKeychain | null {
  const { session, signedIn, changed } = useAccount();
  return session && signedIn ? keychainOf(session, changed) : null;
}

function keychainOf(session: AccountSession, signedOut: () => void): PhoneKeychain {
  const had = kept.get(session);
  if (had) return had;
  const made = new PhoneKeychain(session, keychainHome, () => watching.forEach((read) => read()), signedOut);
  kept.set(session, made);
  return made;
}

/** While the app is in front, cloud environments that wait for their secrets get them. */
export function useKeepUp(): void {
  const keychain = usePhoneKeychain();
  useEffect(() => {
    if (!keychain) return;
    const now = () => void (AppState.currentState === "active" && keychain.keepUp());
    now();
    const every = setInterval(now, 30_000);
    const back = AppState.addEventListener("change", now);
    return () => {
      clearInterval(every);
      back.remove();
    };
  }, [keychain]);
}

const NOTHING: View = { state: null, error: "", offline: false, code: null, failed: {}, giving: [] };

export function useKeychainView(keychain: PhoneKeychain | null): View {
  const subscribe = useCallback((heard: () => void) => keychain?.subscribe(heard) ?? (() => {}), [keychain]);
  return useSyncExternalStore(subscribe, () => keychain?.view ?? NOTHING);
}

/** Reads the keychain now and every `ms` while a screen shows it. */
export function useKeychainReads(keychain: PhoneKeychain | null, ms: number): void {
  useEffect(() => {
    if (!keychain) return;
    void keychain.refresh();
    const every = setInterval(() => void keychain.refresh(), ms);
    return () => clearInterval(every);
  }, [keychain, ms]);
}
