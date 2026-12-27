import { applied, checkHosts, checkVariable, type Contents, type Draft, forCloud, MAX_SECRETS, parseContents, Refused, takenBack, trusts } from "./contents";
import { KNOWN, known } from "./known";

const EMPTY: Contents = { secrets: [], devices: [], environments: [], code_made: 0 };
const draft = (id: string, over: Partial<Draft> = {}): Draft => ({
  id, name: `Key ${id}`, variable: "STRIPE_API_KEY", hosts: ["api.example.com"], value: `value-${id}`, cloud: "every", computers: true, was: null, ...over,
});
const save = (c: Contents, d: Draft, now = 10) => applied(c, { save: d }, now);

test("a secret is checked before it is saved", () => {
  const c = save(EMPTY, draft("z", { name: "Taken", variable: "OTHER_KEY" })).contents;
  const refused = (over: Partial<Draft>) => {
    expect(() => save(c, draft("a", over))).toThrow(Refused);
  };
  refused({ name: " " });
  refused({ name: "x".repeat(61) });
  refused({ name: "a\nb" });
  refused({ name: "tAKEN" });
  for (const variable of ["", "stripe", "1KEY", "A-B", "PATH", "LD_PRELOAD", "GIT_SSH", "X_BASE_URL", "ARAKUN_X", "OTHER_KEY", "CLAUDE_CODE_OAUTH_TOKEN"]) refused({ variable });
  for (const host of ["localhost", "10.0.0.1", "a b.com", "github.com", "api.github.com", "x.arakun.dev", "https://a.com", "-a.com"]) refused({ hosts: [host] });
  refused({ hosts: [" "] });
  refused({ hosts: Array.from({ length: 11 }, (_, i) => `h${i}.example.com`) });
  for (const value of ["", "  ", "a\nb", "é", "x".repeat(8193), "sk-ant-oat01-x"]) refused({ value });
  refused({ value: null });
  const { contents } = save(c, draft("a", { value: " v \n", hosts: [" API.Stripe.com. ", "api.stripe.com", "*.example.com"] }));
  expect(contents.secrets[1]).toMatchObject({ value: "v", hosts: ["api.stripe.com", "*.example.com"], changed: 10 });
  const full = { ...EMPTY, secrets: Array.from({ length: MAX_SECRETS }, (_, i) => ({ ...contents.secrets[1], id: `${i}`, name: `${i}`, variable: `V${i}` })) };
  expect(() => save(full, draft("a"))).toThrow(/full/);
});

test("an edit keeps the value, and the later of two edits wins", () => {
  let c = save(EMPTY, draft("a")).contents;
  const was = c.secrets[0].changed;
  const first = save(c, draft("a", { name: "New", value: null, was }), 20);
  expect(first.clash).toBe(false);
  expect(first.contents.secrets[0]).toMatchObject({ name: "New", value: "value-a", changed: 20 });
  c = first.contents;
  expect(save(c, draft("a", { was }), 30).clash).toBe(true);
  expect(save(applied(c, { delete: "a" }, 25).contents, draft("a", { was }), 30).clash).toBe(true);
});

test("one chosen for an environment goes before one for every", () => {
  let c = save(EMPTY, draft("a")).contents;
  c = save(c, draft("b", { cloud: { only: ["lumen"] } })).contents;
  expect(forCloud(c, "lumen").map((s) => s.id)).toEqual(["b"]);
  expect(forCloud(c, "other").map((s) => s.id)).toEqual(["a"]);
  expect(() => save(c, draft("c", { cloud: { only: ["lumen", "x"] } }))).toThrow(/already uses/);
});

test("a secret is taken back from one environment and given back", () => {
  let c = save(EMPTY, draft("a")).contents;
  c = save(c, draft("b", { variable: "B_KEY", cloud: { only: ["lumen", "x"] } })).contents;
  const step = (change: Parameters<typeof applied>[1]) => (c = applied(c, change, 11).contents);
  step({ takeBack: { id: "a", label: "lumen" } });
  step({ takeBack: { id: "a", label: "lumen" } });
  step({ takeBack: { id: "b", label: "lumen" } });
  expect(forCloud(c, "lumen")).toEqual([]);
  expect(forCloud(c, "x").map((s) => s.id)).toEqual(["b", "a"]);
  expect(takenBack(c, "lumen").map((s) => s.id)).toEqual(["a"]);
  // An edit keeps it.
  expect(save(c, draft("a", { value: null })).contents.secrets[0].except).toEqual(["lumen"]);
  step({ trust: "lumen" });
  step({ trust: "lumen" });
  expect(c.environments).toEqual(["lumen"]);
  step({ giveBack: { id: "a", label: "lumen" } });
  expect("except" in c.secrets[0]).toBe(false);
  step({ takeBack: { id: "a", label: "x" } });
  step({ forget: "x" });
  expect(c.secrets.map((s) => [s.except, s.cloud])).toEqual([[undefined, "every"], [undefined, { only: [] }]]);
  step({ distrust: "lumen" });
  expect(trusts(c, "lumen")).toBe(false);
});

test("what a newer Arakun added stays", () => {
  const plain = `{"secrets":[{"id":"a","name":"A","variable":"A_KEY","hosts":["a.example.com"],"value":"v","cloud":"every","changed":1,"color":"red"}],"devices":[{"id":"d","name":"D","since":1,"os":"x"}],"later":{"a":1}}`;
  const c = parseContents(plain)!;
  const next = save(c, { ...draft("a"), name: "B", variable: "A_KEY", was: 1 }).contents;
  expect(JSON.parse(JSON.stringify(next))).toMatchObject({ later: { a: 1 }, devices: [{ os: "x" }], secrets: [{ name: "B", color: "red" }] });
  for (const bad of ["", "[]", "null", `{"secrets":{}}`, `{"secrets":[{"id":"a"}]}`]) expect(parseContents(bad)).toBeNull();
});

test("a key is known by its start, and can be saved as it is filled in", () => {
  expect(known(" sk-ant-api03-x\n")?.variable).toBe("ANTHROPIC_API_KEY");
  for (const other of ["sk-abc", "sk-ant-oat01-x", "hello", ""]) expect(known(other)).toBeNull();
  for (const k of KNOWN) {
    expect(checkHosts(k.hosts)).toEqual(k.hosts);
    checkVariable(k.variable);
  }
});
