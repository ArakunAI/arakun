import type { CloudKeychain, CloudMachine } from "../cloud";
import { applied, type Contents, type Entry, forCloud } from "./contents";
import { changedFor, differs, due, takes } from "./unlock";

const secret = (part: Partial<Entry> = {}): Entry => ({ id: "s1", name: "Stripe", variable: "STRIPE_API_KEY", hosts: ["api.stripe.com"], value: "sk_test_1", cloud: "every", changed: 1000, ...part });
const contents = (part: Partial<Contents> = {}): Contents => ({ secrets: [secret()], devices: [], environments: ["lumen"], code_made: 1, ...part });
const machine = (part: Partial<CloudMachine> = {}): CloudMachine => ({ label: "lumen", name: "lumen", running: true, snapshot: true, last_active: null, task_ms: 0, stopped: null, keychain: "locked", ...part }) as CloudMachine;

it("gives only an environment the person made or unlocked its secrets without asking", () => {
  expect(due(contents(), machine(), false)).toBe(true);
  expect(due(contents(), machine({ label: "stranger" }), true)).toBe(false);
});

it("waits for one that has no key yet until it runs, and reaches an unlocked one asleep", () => {
  expect(takes(machine({ running: false }))).toBe(false);
  expect(takes(machine({ installing: true }))).toBe(false);
  expect(takes(machine({ keychain: "update" }))).toBe(false);
  expect(takes(machine({ keychain: undefined }))).toBe(false);
  expect(takes(machine({ keychain: "unlocked", running: false }))).toBe(true);
  // Unlocked already: only when what it has is old.
  expect(due(contents(), machine({ keychain: "unlocked" }), false)).toBe(false);
  expect(due(contents(), machine({ keychain: "unlocked" }), true)).toBe(true);
});

it("finds the environments a change is about", () => {
  const before = contents({ environments: ["lumen", "ember"] });
  const { contents: after } = applied(before, { takeBack: { id: "s1", label: "ember" } }, 2000);
  expect(changedFor(before, after)).toEqual(["ember"]);
});

it("tells when an environment may have other secrets than the keychain", () => {
  const secrets = forCloud(contents(), "lumen");
  const has = (part: Partial<CloudKeychain> = {}): CloudKeychain => ({ state: "unlocked", secrets: [{ name: "Stripe", variable: "STRIPE_API_KEY", hosts: ["api.stripe.com"] }], at: 5000, ...part });
  expect(differs(has(), secrets)).toBe(false);
  expect(differs(has({ state: "locked" }), secrets)).toBe(true);
  expect(differs(has({ secrets: [] }), secrets)).toBe(true);
  // The service does not tell a value, so one changed about then counts.
  expect(differs(has({ at: 1100 }), secrets)).toBe(true);
});
