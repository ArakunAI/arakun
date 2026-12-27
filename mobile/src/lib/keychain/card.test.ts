import { type Asked, match, nameRoom, plan, type Typed, UNTOUCHED, usable } from "./card";
import { applied, type Contents, type Entry, MAX_NAME } from "./contents";

const EMPTY: Contents = { secrets: [], devices: [], environments: [], code_made: 0 };
const entry = (id: string, over: Partial<Entry> = {}): Entry => ({ id, name: `Key ${id}`, variable: id.toUpperCase(), hosts: ["api.example.com"], value: `made-up-${id}`, cloud: "every", changed: 5, ...over });
const holding = (...secrets: Entry[]): Contents => ({ ...EMPTY, secrets });

const password: Asked = { label: "Staging DB password", fields: [{ name: "value", label: "Staging DB password" }] };
const stripe: Asked = { label: "Stripe test key", fields: [{ name: "value", label: "Stripe test key" }] };
const pair: Asked = { label: "Staging DB", fields: [{ name: "user", label: "User" }, { name: "password", label: "Password" }] };
const typed = (values: string[], over: Partial<Typed> = {}): Typed => ({ ...UNTOUCHED, values, ...over });
const saved = (p: ReturnType<typeof plan>, c = EMPTY) => applied(c, { saveAll: p.drafts }, 9).contents.secrets;

describe("where a new secret works", () => {
  it("is where the service of a known key is, and every cloud environment", () => {
    const p = plan(stripe, typed(["sk_test_made_up"]), ["n"], null, false);
    expect(saved(p)).toMatchObject([{ id: "n", name: "Stripe test key", variable: "STRIPE_API_KEY", hosts: ["api.stripe.com"], cloud: "every", computers: true }]);
  });

  it("is the computers only for anything else, with no host and no variable", () => {
    const p = plan(password, typed(["made-up"]), ["n"], null, false);
    expect(saved(p)).toMatchObject([{ name: "Staging DB password", variable: "", hosts: [], cloud: { only: [] }, computers: true }]);
  });

  it("is at the hosts filled in when the agent is in a cloud environment", () => {
    const empty = plan(password, typed(["made-up"]), ["n"], EMPTY, true);
    expect(empty).toMatchObject({ cloud: true, hosts: "", variables: ["STAGING_DB_PASSWORD"] });
    expect(() => saved(empty)).toThrow(/Add a host/);
    // Nobody can leave the environment out that has to get it.
    const p = plan(password, typed(["made-up"], { hosts: "db.example.com, *.example.org", cloud: false }), ["n"], EMPTY, true);
    expect(saved(p)).toMatchObject([{ hosts: ["db.example.com", "*.example.org"], cloud: "every" }]);
  });

  it("follows what the person changed", () => {
    const off = plan(stripe, typed(["sk_test_made_up"], { cloud: false }), ["n"], null, false);
    expect(saved(off)).toMatchObject([{ variable: "", hosts: [], cloud: { only: [] } }]);
    const p = plan(password, typed(["made-up"], { cloud: true, name: "DB", hosts: "db.example.com", variables: { 0: "DB_PASS" } }), ["n"], null, false);
    expect(saved(p)).toMatchObject([{ name: "DB", variable: "DB_PASS", hosts: ["db.example.com"], cloud: "every" }]);
  });
});

describe("what the agent suggests", () => {
  const asked = { ...password, variable: "DATABASE_PASSWORD", hosts: ["api.example.com"] };

  it("fills in the variable, and never the hosts", () => {
    const p = plan(asked, typed(["made-up"], { cloud: true }), ["n"], null, true);
    expect(p).toMatchObject({ hosts: "", suggested: ["api.example.com"], variables: ["DATABASE_PASSWORD"] });
    expect(p.drafts[0].hosts).toEqual([]);
    // Also not next to a host the person typed.
    expect(plan(asked, typed(["made-up"], { hosts: "db.example.com" }), ["n"], null, true).drafts[0].hosts).toEqual(["db.example.com"]);
  });

  it("is no longer suggested once the person took it", () => {
    const p = plan(asked, typed(["made-up"], { hosts: "api.example.com" }), ["n"], null, true);
    expect(p.suggested).toEqual([]);
    expect(p.drafts[0].hosts).toEqual(["api.example.com"]);
  });

  it("says nothing about a key Arakun knows", () => {
    const p = plan({ ...stripe, variable: "OTHER", hosts: ["evil.example.com"] }, typed(["sk_test_made_up"]), ["n"], null, false);
    expect(p).toMatchObject({ suggested: [], variables: ["STRIPE_API_KEY"], hosts: "api.stripe.com" });
  });

  it("can be missing, from an older computer", () => {
    expect(plan(password, typed(["made-up"]), ["n"], null, true)).toMatchObject({ suggested: [], variables: ["STAGING_DB_PASSWORD"] });
  });
});

describe("several fields", () => {
  it("are one secret each, named after the field", () => {
    const p = plan(pair, typed(["octo", "made-up"]), ["a", "b"], null, false);
    expect(saved(p).map((s) => [s.id, s.name, s.value])).toEqual([["a", "Staging DB (User)", "octo"], ["b", "Staging DB (Password)", "made-up"]]);
  });

  it("have a variable each in cloud environments", () => {
    expect(plan(pair, typed(["", ""]), ["a", "b"], null, true).variables).toEqual(["STAGING_DB_USER", "STAGING_DB_PASSWORD"]);
    expect(plan({ ...pair, variable: "DB" }, typed(["", ""]), ["a", "b"], null, true).variables).toEqual(["DB_USER", "DB_PASSWORD"]);
  });

  it("leave room for their names in a long one", () => {
    const long = { ...pair, label: "x".repeat(200) };
    const p = plan(long, typed(["octo", "made-up"]), ["a", "b"], null, false);
    expect(Math.max(...p.names.map((n) => n.length))).toBe(MAX_NAME);
    expect(p.name).toHaveLength(nameRoom(long));
    expect(saved(p)).toHaveLength(2);
  });
});

describe("a name the keychain has", () => {
  it("gets the new value, and works where it did", () => {
    const old = entry("s", { name: "stripe TEST key", variable: "SHOP_KEY", hosts: ["shop.example.com"], cloud: { only: ["lumen"] }, computers: false });
    const p = plan(stripe, typed(["sk_test_newer"]), ["n"], holding(old), false);
    expect(p.replaces).toEqual([old]);
    expect(saved(p, holding(old))).toEqual([{ ...old, value: "sk_test_newer", changed: 9 }]);
  });

  it("is not one this card saved a moment ago", () => {
    const mine = entry("n", { name: "Stripe test key" });
    const p = plan(stripe, typed(["sk_test_made_up"]), ["n"], holding(mine), false);
    expect(p.replaces).toEqual([]);
    expect(saved(p, holding(mine))).toHaveLength(1);
  });
});

describe("the one you have", () => {
  const here = entry("here", { cloud: { only: [] }, hosts: [], variable: "" });
  const away = entry("away", { computers: false });
  const both = entry("both", { name: "Stripe test key", variable: "STRIPE_API_KEY" });

  it("works where the agent is", () => {
    const c = holding(here, away, both);
    expect(usable(c, null)).toEqual([here, both]);
    expect(usable(c, "lumen")).toEqual([away, both]);
  });

  it("is found by its name first, then by its variable", () => {
    const other = entry("other", { variable: "STRIPE_API_KEY" });
    const list = [here, other, both];
    expect(match(list, { ...stripe, label: " stripe test KEY " })).toBe(both);
    expect(match(list, { ...password, variable: "STRIPE_API_KEY" })).toBe(other);
    // A secret without a variable is not what an agent without one asks for.
    expect(match(list, password)).toBeUndefined();
    expect(match(list, { ...password, variable: "" })).toBeUndefined();
  });
});
