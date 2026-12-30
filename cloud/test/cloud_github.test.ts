// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// A cloud machine's GitHub access: which requests are git's, the app's JWT,
// the token for one repository and who may have it, and the handler git's
// traffic goes through, against a fake GitHub App API.
import { env, runInDurableObject } from "cloudflare:test";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { CLOUD_FLAG } from "../src/access_requests";
import {
  ANONYMOUS_MS,
  API_READ,
  API_WRITE,
  appJwt,
  basicAuth,
  GitHubGit,
  installUrl,
  NO_RECENT_REPO,
  parseApiRequest,
  parseGitRequest,
  pkcs1ToPkcs8,
  RECENT_REPO_MS,
  TOKEN_MARGIN_MS,
  TokenCache,
  UNCLEAR_REPO,
} from "../src/cloud_github";
import { sweepCopies } from "../src/cloud_copy";
import { MachineLife, newMachineKey, type MachineRecord } from "../src/cloud_machine";
import { fromB64url } from "../src/util";
import { ADMIN, as, call, signIn, signInByEmail } from "./helpers";

let nextId = 90_000;

/// What the fake GitHub App API knows and was asked.
const app = {
  /// `owner/repo` (lower case) → installation ID, for repositories it is on.
  installed: new Map<string, number>(),
  /// `owner/repo` (lower case) → GitHub login → permission.
  perms: new Map<string, Map<string, string>>(),
  /// GitHub user ID → login.
  logins: new Map<number, string>(),
  /// The bodies of the token requests, and the tokens revoked.
  minted: [] as { installation: number; body: { repositories: string[]; permissions: Record<string, string> } }[],
  revoked: [] as string[],
  /// What git's requests looked like when they reached github.com.
  git: [] as Request[],
  /// `owner/repo` (lower case) that github.com answers 401 without a token.
  private: new Set<string>(),
  /// The JWTs the app signed in with.
  jwts: [] as string[],
  /// Installation ID → the permissions it accepted, and its account; by
  /// default all the app asks for, on a user.
  grants: new Map<number, Record<string, string>>(),
  orgs: new Set<number>(),
  /// What the API's own requests looked like when they reached api.github.com,
  /// with their bodies.
  api: [] as { method: string; path: string; auth: string | null; body: string }[],
  /// Installation ID → the account it is on and the repositories it covers,
  /// for connecting GitHub in a setup.
  installs: new Map<number, { account: { id: number; login: string }; repos: string[]; suspended?: boolean }>(),
  /// How often GitHub was asked about an installation by its ID.
  looked: 0,
  /// GitHub's App API is down.
  down: false,
  /// Tokens GitHub no longer takes, though their hour is not over.
  ended: new Set<string>(),
};

const ALL_GRANTED = { ...API_WRITE, contents: "write" };

function repoKey(owner: string, repo: string): string {
  return `${owner}/${repo}`.toLowerCase();
}

beforeEach(() => {
  app.installed.clear();
  app.perms.clear();
  app.logins.clear();
  app.minted = [];
  app.revoked = [];
  app.git = [];
  app.jwts = [];
  app.private.clear();
  app.grants.clear();
  app.orgs.clear();
  app.api = [];
  app.installs.clear();
  app.looked = 0;
  app.down = false;
  app.ended.clear();
  const prior = vi.mocked(globalThis.fetch).getMockImplementation()!;
  vi.mocked(globalThis.fetch).mockImplementation(async (input, init) => {
    const req = new Request(input, init);
    const url = new URL(req.url);
    const auth = req.headers.get("Authorization") ?? "";
    const ended = [...app.ended].some((t) => auth === basicAuth(t) || auth === `Bearer ${t}`);
    if (url.hostname === "github.com") {
      app.git.push(req);
      if (ended) return new Response("Invalid username or token.", { status: 401 });
      const git = parseGitRequest(url);
      if (git && app.private.has(repoKey(git.owner, git.repo)) && !auth) return new Response("Authentication required", { status: 401 });
      return new Response("pack", { status: 200 });
    }
    if (url.hostname !== "api.github.com") return prior(input, init);
    const install = (id: number | undefined) => {
      if (app.down) return Response.json({ message: "Server Error" }, { status: 500 });
      const on = id === undefined ? undefined : app.installs.get(id);
      return on
        ? Response.json({ id, account: on.account, suspended_at: on.suspended ? "2026-12-01T00:00:00Z" : null })
        : Response.json({ message: "Not Found" }, { status: 404 });
    };
    const byId = /^\/app\/installations\/(\d+)$/.exec(url.pathname);
    if (byId) {
      app.looked++;
      return install(Number(byId[1]));
    }
    const byLogin = /^\/users\/([^/]+)\/installation$/.exec(url.pathname);
    if (byLogin) return install([...app.installs].find(([, on]) => on.account.login === byLogin[1])?.[0]);
    if (url.pathname === "/installation/repositories") {
      const minted = app.minted[Number(auth.replace("Bearer ghs_", "")) - 1]!;
      return Response.json({ repositories: app.installs.get(minted.installation)!.repos.map((full_name) => ({ full_name })) });
    }
    let m = /^\/repos\/([^/]+)\/([^/]+)\/installation$/.exec(url.pathname);
    if (m && req.method === "GET") {
      app.jwts.push(auth.replace(/^Bearer /, ""));
      const id = app.installed.get(repoKey(m[1]!, m[2]!));
      if (!id) return Response.json({ message: "Not Found" }, { status: 404 });
      return Response.json({
        id,
        account: { login: m[1], type: app.orgs.has(id) ? "Organization" : "User" },
        permissions: app.grants.get(id) ?? ALL_GRANTED,
      });
    }
    m = /^\/app\/installations\/(\d+)\/access_tokens$/.exec(url.pathname);
    if (m && req.method === "POST") {
      const body = await req.json<{ repositories: string[]; permissions: Record<string, string> }>();
      app.minted.push({ installation: Number(m[1]), body });
      const n = app.minted.length;
      return Response.json({ token: `ghs_${n}`, expires_at: new Date(Date.now() + 3600_000).toISOString() }, { status: 201 });
    }
    m = /^\/user\/(\d+)$/.exec(url.pathname);
    if (m && req.method === "GET" && auth.startsWith("Bearer ghs_")) {
      const login = app.logins.get(Number(m[1]));
      return login ? Response.json({ id: Number(m[1]), login }) : Response.json({ message: "Not Found" }, { status: 404 });
    }
    m = /^\/repos\/([^/]+)\/([^/]+)\/collaborators\/([^/]+)\/permission$/.exec(url.pathname);
    if (m && req.method === "GET") {
      const level = app.perms.get(repoKey(m[1]!, m[2]!))?.get(m[3]!.toLowerCase());
      return level ? Response.json({ permission: level }) : Response.json({ message: "Not Found" }, { status: 404 });
    }
    if (url.pathname === "/installation/token" && req.method === "DELETE") {
      app.revoked.push(auth.replace(/^Bearer /, ""));
      return new Response(null, { status: 204 });
    }
    // The API gh uses; sign-in's own calls go to the fake behind this one.
    if (url.pathname === "/graphql" || url.pathname === "/rate_limit" || url.pathname.startsWith("/repos/")) {
      app.api.push({ method: req.method, path: url.pathname, auth: req.headers.get("Authorization"), body: await req.text() });
      if (ended) return Response.json({ message: "Bad credentials" }, { status: 401 });
      return Response.json({ data: {} });
    }
    return prior(input, init);
  });
});

/// An owner with the `cloud` flag and a machine record, signed in with GitHub.
async function owner(flag = true): Promise<{ accountId: number; githubId: number; login: string }> {
  const id = nextId++;
  const login = `dev${id}`;
  const me = await signIn(id, login);
  if (flag) expect((await call("PUT", `/admin/users/${me.account_id}/flags/${CLOUD_FLAG}`, ADMIN)).status).toBe(200);
  app.logins.set(id, login);
  return { accountId: me.account_id, githubId: id, login };
}

async function machineFor(accountId: number): Promise<MachineRecord> {
  return { ...(await newMachineKey()), githubId: accountId, name: "Cloud", base: "https://app.arakun.dev" };
}

/// Runs `body` with a machine's lifecycle, with no container.
async function withMachine<T>(m: MachineRecord, body: (life: MachineLife) => Promise<T>): Promise<T> {
  const stub = env.CLOUD_MACHINE!.getByName(m.label);
  return runInDurableObject(stub, async (_i, state) => {
    const life = new MachineLife(state.storage, undefined, env);
    if (!(await life.record())) await life.create(m);
    return body(life);
  });
}

function give(owner: string, repo: string, login: string, permission: string, installation = 77): void {
  app.installed.set(repoKey(owner, repo), installation);
  const perms = app.perms.get(repoKey(owner, repo)) ?? new Map<string, string>();
  perms.set(login.toLowerCase(), permission);
  app.perms.set(repoKey(owner, repo), perms);
}

describe("a git request on github.com", () => {
  const parse = (u: string) => parseGitRequest(new URL(u));

  it("names the repository and whether it pushes", () => {
    expect(parse("https://github.com/octo/hello.git/info/refs?service=git-upload-pack")).toEqual({ owner: "octo", repo: "hello", push: false });
    expect(parse("https://github.com/octo/hello/git-upload-pack")).toEqual({ owner: "octo", repo: "hello", push: false });
    expect(parse("https://github.com/octo/hello.git/info/refs?service=git-receive-pack")).toEqual({ owner: "octo", repo: "hello", push: true });
    expect(parse("https://github.com/octo/hello.git/git-receive-pack")).toEqual({ owner: "octo", repo: "hello", push: true });
    expect(parse("https://github.com/Octo-Org/my.repo.git/git-upload-pack")).toEqual({ owner: "Octo-Org", repo: "my.repo", push: false });
  });

  it("is nothing for the rest of github.com", () => {
    for (const u of [
      "https://github.com/octo/hello",
      "https://github.com/octo/hello.git/info/refs",
      "https://github.com/octo/hello.git/info/refs?service=other",
      "https://github.com/octo/hello/releases/download/v1/x.tar.gz",
      "https://github.com/octo/../git-upload-pack",
      "https://github.com/octo/.git/git-upload-pack",
      "https://github.com/login/oauth/access_token",
    ]) {
      expect(parse(u), u).toBeNull();
    }
  });
});

describe("the app's JWT", () => {
  it("is signed with the PKCS#1 key GitHub hands out, for nine minutes from a minute back", async () => {
    const jwt = await appJwt(env, 1_000_000);
    const [head, claims, sig] = jwt.split(".");
    const dec = (p: string) => JSON.parse(new TextDecoder().decode(fromB64url(p)!));
    expect(dec(head!)).toEqual({ alg: "RS256", typ: "JWT" });
    expect(dec(claims!)).toEqual({ iat: 999_940, exp: 1_000_540, iss: "4242" });
    const pub = await crypto.subtle.importKey("jwk", JSON.parse(env.TEST_GITHUB_APP_PUBLIC), { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" }, false, ["verify"]);
    const ok = await crypto.subtle.verify("RSASSA-PKCS1-v1_5", pub, fromB64url(sig!)!, new TextEncoder().encode(`${head}.${claims}`));
    expect(ok).toBe(true);
  });

  it("wraps a long PKCS#1 key with DER lengths of two bytes", () => {
    const out = pkcs1ToPkcs8(new Uint8Array(1200));
    expect([...out.slice(0, 4)]).toEqual([0x30, 0x82, 0x04, 0xc6]);
    expect(out.length).toBe(4 + 0x4c6);
  });
});

describe("the token cache", () => {
  it("gives a token back until it has ten minutes left, per repository and access", () => {
    const cache = new TokenCache();
    const read = { owner: "Octo", repo: "Hello", push: false };
    cache.put(read, "t1", 1_000_000 + TOKEN_MARGIN_MS + 1);
    expect(cache.get({ owner: "octo", repo: "hello", push: false }, 1_000_000)).toEqual({ token: "t1", expiresAt: 1_000_000 + TOKEN_MARGIN_MS + 1 });
    expect(cache.get({ ...read, push: true }, 1_000_000)).toBeNull();
    expect(cache.get(read, 1_000_001)).toBeNull();
  });

  it("lets a fetch go on without a token for a short while", () => {
    const cache = new TokenCache();
    const read = { owner: "octo", repo: "public", push: false };
    cache.putAnonymous(read, "no", 1_000_000);
    expect(cache.get(read, 1_000_000 + ANONYMOUS_MS - 1)).toEqual({ refused: "no", anonymous: true });
    expect(cache.get(read, 1_000_000 + ANONYMOUS_MS)).toBeNull();
  });
});

describe("a machine's access to a repository", () => {
  it("is a token for that one repository, read for a fetch and write for a push, made once", async () => {
    const me = await owner();
    give("octo", "hello", me.login, "write");
    const m = await machineFor(me.accountId);
    await withMachine(m, async (life) => {
      const read = await life.gitAccess({ owner: "octo", repo: "hello", push: false });
      expect(read).toMatchObject({ token: "ghs_1" });
      expect(await life.gitAccess({ owner: "octo", repo: "hello", push: false })).toMatchObject({ token: "ghs_1" });
      expect(await life.gitAccess({ owner: "octo", repo: "hello", push: true })).toMatchObject({ token: "ghs_2" });
    });
    expect(app.minted).toEqual([
      { installation: 77, body: { repositories: ["hello"], permissions: { contents: "read", metadata: "read" } } },
      { installation: 77, body: { repositories: ["hello"], permissions: { contents: "write", metadata: "read" } } },
    ]);
    // The JWTs name the app and come from its key.
    expect(app.jwts.length).toBe(2);
  });

  it("is refused with the install link where the app is not installed", async () => {
    const me = await owner();
    const m = await machineFor(me.accountId);
    const got = await withMachine(m, (life) => life.gitAccess({ owner: "octo", repo: "private", push: false }));
    // A fetch may still go on without a token: the repository may be public.
    expect(got).toEqual({ refused: expect.stringContaining(installUrl(env)), anonymous: true });
    expect(installUrl(env)).toBe("https://github.com/apps/arakun-cloud-test/installations/new");
    expect(app.minted).toEqual([]);
  });

  it("is refused when the owner's GitHub account may not do it, and the token is ended", async () => {
    const me = await owner();
    give("octo", "hello", me.login, "read");
    app.installed.set(repoKey("someone", "else"), 78);
    const m = await machineFor(me.accountId);
    await withMachine(m, async (life) => {
      expect(await life.gitAccess({ owner: "octo", repo: "hello", push: true })).toEqual({ refused: expect.stringContaining("cannot write to it"), anonymous: false });
      // Installed by someone else, on a repository the owner cannot see.
      expect(await life.gitAccess({ owner: "someone", repo: "else", push: false })).toEqual({ refused: expect.stringContaining("has no access to it"), anonymous: true });
      expect(await life.gitAccess({ owner: "octo", repo: "hello", push: false })).toMatchObject({ token: "ghs_3" });
    });
    expect(app.revoked).toEqual(["ghs_1", "ghs_2"]);
  });

  it("is refused for an account without the flag, or without GitHub", async () => {
    const me = await owner(false);
    give("octo", "hello", me.login, "admin");
    expect(await withMachine(await machineFor(me.accountId), (life) => life.gitAccess({ owner: "octo", repo: "hello", push: false }))).toEqual({
      refused: expect.stringContaining("may not run a cloud machine"),
    });
    const byEmail = await signInByEmail(`cloud${nextId++}@example.com`);
    expect((await call("PUT", `/admin/users/${byEmail.account_id}/flags/${CLOUD_FLAG}`, ADMIN)).status).toBe(200);
    expect(await withMachine(await machineFor(byEmail.account_id), (life) => life.gitAccess({ owner: "octo", repo: "hello", push: false }))).toEqual({
      refused: expect.stringContaining("sign in to Arakun with GitHub"),
      anonymous: true,
    });
    expect(app.minted).toEqual([]);
  });
});

describe("the handler of a machine's github.com traffic", () => {
  async function handler(label: string): Promise<GitHubGit> {
    return new GitHubGit({ props: { label }, waitUntil() {} } as unknown as ExecutionContext, env);
  }

  async function machine(): Promise<{ label: string; login: string }> {
    const me = await owner();
    const m = await machineFor(me.accountId);
    await env.CLOUD_MACHINE!.getByName(m.label).create(m);
    return { label: m.label, login: me.login };
  }

  it("adds the token to git's requests and passes them on", async () => {
    const { label, login } = await machine();
    give("octo", "hello", login, "maintain");
    const h = await handler(label);
    const res = await h.fetch(
      new Request("https://github.com/octo/hello.git/git-receive-pack", { method: "POST", headers: { Authorization: "Basic bm9wZQ==" }, body: "pack" }),
    );
    expect(res.status).toBe(200);
    expect(app.git.length).toBe(1);
    expect(app.git[0]!.headers.get("Authorization")).toBe(basicAuth("ghs_1"));
    expect(app.git[0]!.redirect).toBe("manual");
    expect(await app.git[0]!.text()).toBe("pack");
  });

  it("gets a new token when GitHub ended the one it has, as when the app is installed again", async () => {
    const { label, login } = await machine();
    give("octo", "hello", login, "write", 77);
    const h = await handler(label);
    const refs = () => h.fetch(new Request("https://github.com/octo/hello.git/info/refs?service=git-upload-pack"));
    expect((await refs()).status).toBe(200);
    app.ended.add("ghs_1");
    give("octo", "hello", login, "write", 78);
    expect((await refs()).status).toBe(200);
    expect(app.git.map((r) => r.headers.get("Authorization"))).toEqual(["ghs_1", "ghs_1", "ghs_2"].map(basicAuth));
    expect(app.minted.map((t) => t.installation)).toEqual([77, 78]);
    // A pack is sent once: its answer goes back, and the next request has a new token.
    app.ended.add("ghs_2");
    const pack = () => h.fetch(new Request("https://github.com/octo/hello.git/git-upload-pack", { method: "POST", body: "want" }));
    expect((await pack()).status).toBe(401);
    expect((await pack()).status).toBe(200);
    expect(app.git.at(-1)!.headers.get("Authorization")).toBe(basicAuth("ghs_3"));
  });

  it("asks for a new token once, and says so when the app is gone", async () => {
    const { label, login } = await machine();
    give("octo", "hello", login, "write");
    app.private.add(repoKey("octo", "hello"));
    const h = await handler(label);
    const refs = () => h.fetch(new Request("https://github.com/octo/hello.git/info/refs?service=git-upload-pack"));
    app.ended.add("ghs_1").add("ghs_2");
    expect((await refs()).status).toBe(401);
    expect(app.git.length).toBe(2);
    expect((await refs()).status).toBe(200);
    app.ended.add("ghs_3");
    app.installed.clear();
    const gone = await refs();
    expect(gone.status).toBe(403);
    expect(await gone.text()).toContain(installUrl(env));
  });

  it("refuses a private repository without the app in words git shows, with the link", async () => {
    const { label } = await machine();
    app.private.add(repoKey("octo", "nope"));
    const res = await (await handler(label)).fetch(new Request("https://github.com/octo/nope.git/info/refs?service=git-upload-pack"));
    expect(res.status).toBe(403);
    expect(res.headers.get("Content-Type")).toMatch(/^text\/plain/);
    expect(await res.text()).toContain(installUrl(env));
    expect(app.git.map((r) => r.headers.get("Authorization"))).toEqual([null]);
  });

  it("fetches a public repository without the app with no token, and asks GitHub once", async () => {
    const { label } = await machine();
    const h = await handler(label);
    const refs = await h.fetch(new Request("https://github.com/octo/open.git/info/refs?service=git-upload-pack"));
    expect(refs.status).toBe(200);
    const pack = await h.fetch(new Request("https://github.com/octo/open.git/git-upload-pack", { method: "POST", body: "want" }));
    expect(pack.status).toBe(200);
    expect(app.git.map((r) => r.headers.get("Authorization"))).toEqual([null, null]);
    expect(app.jwts.length).toBe(1);
    // A push gets no such pass.
    const push = await h.fetch(new Request("https://github.com/octo/open.git/info/refs?service=git-receive-pack"));
    expect(push.status).toBe(403);
    expect(app.git.length).toBe(2);
  });

  it("passes the rest of github.com on without a token, and nothing to another host", async () => {
    const { label } = await machine();
    const h = await handler(label);
    expect((await h.fetch(new Request("https://github.com/octo/hello/archive/main.zip"))).status).toBe(200);
    expect(app.git[0]!.headers.get("Authorization")).toBeNull();
    expect((await h.fetch(new Request("https://evil.example/octo/hello.git/git-upload-pack"))).status).toBe(421);
    expect((await h.fetch(new Request("http://github.com/octo/hello.git/git-upload-pack"))).status).toBe(421);
    expect(app.git.length).toBe(1);
    expect(app.minted).toEqual([]);
  });
});

describe("the files of a server release", () => {
  const base = "https://github.com/ArakunAI/arakun/releases/download/v1.2.3/";
  const ask = async (url: string) => {
    const work: Promise<unknown>[] = [];
    const h = new GitHubGit({ props: { label: "l" }, waitUntil: (p: Promise<unknown>) => work.push(p) } as unknown as ExecutionContext, env);
    const res = await h.fetch(new Request(url));
    const text = await res.text();
    await Promise.all(work);
    return { status: res.status, text };
  };
  /// GitHub answers with `body`, and says how long it is.
  const answer = (status: number, body: string, length = body.length) =>
    vi.mocked(globalThis.fetch).mockImplementation(async (input) => {
      app.git.push(new Request(input as RequestInfo));
      return new Response(body, { status, headers: { "Content-Length": String(length) } });
    });

  it("come from GitHub once, and stay until the Worker names another release", async () => {
    answer(200, "sums");
    expect(await ask(`${base}SHA256SUMS`)).toEqual({ status: 200, text: "sums" });
    answer(429, "slow down");
    expect(await ask(`${base}SHA256SUMS`)).toEqual({ status: 200, text: "sums" });
    expect(app.git).toHaveLength(1);
    const before = env.CLOUD_SERVER_VERSION;
    try {
      env.CLOUD_SERVER_VERSION = "v1.2.3";
      await sweepCopies(env);
      expect(await env.COPIES!.head("releases/v1.2.3/SHA256SUMS")).not.toBeNull();
      env.CLOUD_SERVER_VERSION = "v1.2.4";
      await sweepCopies(env);
      expect(await env.COPIES!.head("releases/v1.2.3/SHA256SUMS")).toBeNull();
    } finally {
      env.CLOUD_SERVER_VERSION = before;
    }
  });

  it("are not kept when GitHub refuses, nor any other file", async () => {
    answer(429, "slow down");
    expect((await ask(`${base}SHA256SUMS`)).status).toBe(429);
    answer(200, "x");
    await ask(`${base}arakun-v1.2.3-macos.dmg`);
    await ask("https://github.com/evil/arakun/releases/download/v1.2.3/SHA256SUMS");
    expect((await env.COPIES!.list({ prefix: "releases/" })).objects).toEqual([]);
  });
});

describe("an api.github.com request", () => {
  const url = (path: string) => new URL(`https://api.github.com${path}`);
  const gql = (query: string, variables?: unknown) => parseApiRequest("POST", url("/graphql"), JSON.stringify({ query, variables }));

  it("is about the repository of a REST path, and writes with any method but GET and HEAD", () => {
    expect(parseApiRequest("GET", url("/repos/octo/hello/pulls/3"))).toEqual({ target: { owner: "octo", repo: "hello" }, write: false });
    expect(parseApiRequest("POST", url("/repos/octo/hello/issues/3/comments"))).toEqual({ target: { owner: "octo", repo: "hello" }, write: true });
    expect(parseApiRequest("GET", url("/repos/octo"))).toBeNull();
    expect(parseApiRequest("GET", url("/repos/octo/%E0%A4%A"))).toEqual({ target: "unclear", write: false });
    expect(parseApiRequest("GET", url("/user"))).toBeNull();
    expect(parseApiRequest("GET", url("/graphql"))).toBeNull();
  });

  it("is about the repository a GraphQL document names, by literal or variable", () => {
    expect(gql('query { repository(owner: "octo", name: "hello") { id } }')).toEqual({ target: { owner: "octo", repo: "hello" }, write: false });
    expect(
      gql("query RepositoryInfo($owner: String!, $name: String!) { repository(owner: $owner, name: $name) { id pullRequests(first: 1) { nodes { id } } } }", {
        owner: "octo",
        name: "hello",
      }),
    ).toEqual({ target: { owner: "octo", repo: "hello" }, write: false });
    // The same one twice, in other cases, is one.
    expect(gql('{ a: repository(owner: "Octo", name: "Hello") { id } b: repository(owner: "octo", name: "hello") { id } }')!.target).toEqual({ owner: "Octo", repo: "Hello" });
  });

  it("is a change when it is a mutation, and names no repository when it names node IDs", () => {
    expect(gql('mutation PullRequestCreate($input: CreatePullRequestInput!) { createPullRequest(input: $input) { pullRequest { url } } }', { input: { repositoryId: "R_1" } })).toEqual({
      target: null,
      write: true,
    });
    // Not in a comment or a string.
    expect(gql('# mutation\nquery { repository(owner: "octo", name: "hello") { issue(number: 1) { title(x: "mutation") } } }')).toEqual({
      target: { owner: "octo", repo: "hello" },
      write: false,
    });
    // A field that only looks like it: no arguments, so no repository.
    expect(gql("query { node(id: \"X\") { ... on PullRequest { repository { name } } } }")).toEqual({ target: null, write: false });
  });

  it("is unclear with two repositories, a name it cannot read, or a body that is not GraphQL", () => {
    expect(gql('{ repository(owner: "octo", name: "a") { id } other: repository(owner: "octo", name: "b") { id } }')!.target).toBe("unclear");
    expect(gql("{ repository(owner: $o, name: \"a\") { id } }", {})!.target).toBe("unclear");
    expect(gql('{ repository(name: "a") { id } }')!.target).toBe("unclear");
    expect(gql('{ repository(owner: "octo/../x", name: "a") { id } }')!.target).toBe("unclear");
    expect(parseApiRequest("POST", url("/graphql"), "not json")).toEqual({ target: "unclear", write: true });
  });
});

describe("a machine's access to the API of a repository", () => {
  it("is a token for that one repository with the API's permissions, read or write", async () => {
    const me = await owner();
    give("octo", "hello", me.login, "write");
    await withMachine(await machineFor(me.accountId), async (life) => {
      expect(await life.apiAccess({ owner: "octo", repo: "hello" }, false)).toMatchObject({ token: "ghs_1" });
      expect(await life.apiAccess({ owner: "octo", repo: "hello" }, true)).toMatchObject({ token: "ghs_2" });
      // git's token is its own.
      expect(await life.gitAccess({ owner: "octo", repo: "hello", push: false })).toMatchObject({ token: "ghs_3" });
    });
    expect(app.minted.map((t) => t.body)).toEqual([
      { repositories: ["hello"], permissions: API_READ },
      { repositories: ["hello"], permissions: API_WRITE },
      { repositories: ["hello"], permissions: { contents: "read", metadata: "read" } },
    ]);
    expect(API_WRITE).toMatchObject({ contents: "read", actions: "read", pull_requests: "write", issues: "write" });
  });

  it("goes without the permissions a pull request does not need where the installation lacks them", async () => {
    const me = await owner();
    give("octo", "hello", me.login, "write", 79);
    // What the live app has: no Issues.
    const granted = { metadata: "read", contents: "write", pull_requests: "write", checks: "read", actions: "read", statuses: "read" };
    app.grants.set(79, granted);
    give("octo", "read-issues", me.login, "write", 82);
    app.grants.set(82, { metadata: "read", contents: "write", pull_requests: "write", issues: "read" });
    await withMachine(await machineFor(me.accountId), async (life) => {
      expect(await life.apiAccess({ owner: "octo", repo: "hello" }, false)).toMatchObject({ token: "ghs_1" });
      expect(await life.apiAccess({ owner: "octo", repo: "hello" }, true)).toMatchObject({ token: "ghs_2" });
      expect(await life.apiAccess({ owner: "octo", repo: "read-issues" }, true)).toMatchObject({ token: "ghs_3" });
    });
    expect(app.minted.map((t) => t.body.permissions)).toEqual([
      { ...granted, contents: "read", pull_requests: "read" },
      { ...granted, contents: "read" },
      { metadata: "read", contents: "read", pull_requests: "write", issues: "read" },
    ]);
  });

  it("is refused with the settings link where the new permissions are not accepted", async () => {
    const me = await owner();
    give("octo", "hello", me.login, "write", 80);
    give("acme", "site", me.login, "write", 81);
    app.grants.set(80, { contents: "write", metadata: "read" });
    app.grants.set(81, { contents: "write", metadata: "read", pull_requests: "read" });
    app.orgs.add(81);
    await withMachine(await machineFor(me.accountId), async (life) => {
      expect(await life.apiAccess({ owner: "octo", repo: "hello" }, false)).toEqual({ refused: expect.stringContaining("https://github.com/settings/installations/80") });
      expect(await life.apiAccess({ owner: "acme", repo: "site" }, true)).toEqual({
        refused: expect.stringContaining("https://github.com/organizations/acme/settings/installations/81"),
      });
      // git goes on as before.
      expect(await life.gitAccess({ owner: "octo", repo: "hello", push: true })).toMatchObject({ token: "ghs_1" });
    });
  });

  it("refuses a change where the owner may only read", async () => {
    const me = await owner();
    give("octo", "hello", me.login, "triage");
    await withMachine(await machineFor(me.accountId), async (life) => {
      expect(await life.apiAccess({ owner: "octo", repo: "hello" }, true)).toEqual({ refused: expect.stringContaining("will not change octo/hello"), anonymous: false });
      expect(await life.apiAccess({ owner: "octo", repo: "hello" }, false)).toMatchObject({ token: "ghs_2" });
    });
  });

  it("is for the repository named last when it names none, for five minutes", async () => {
    const me = await owner();
    give("octo", "hello", me.login, "write");
    await withMachine(await machineFor(me.accountId), async (life) => {
      expect(await life.apiAccess(null, true, 1_000)).toEqual({ refused: NO_RECENT_REPO });
      await life.apiAccess({ owner: "octo", repo: "hello" }, false, 2_000);
      expect(await life.apiAccess(null, true, 2_000 + RECENT_REPO_MS)).toMatchObject({ token: "ghs_2" });
      expect(await life.apiAccess(null, true, 2_001 + RECENT_REPO_MS)).toEqual({ refused: NO_RECENT_REPO });
    });
    expect(app.minted[1]!.body.permissions).toEqual(API_WRITE);
  });
});

describe("the handler of a machine's api.github.com traffic", () => {
  async function handler(label: string): Promise<GitHubGit> {
    return new GitHubGit({ props: { label }, waitUntil() {} } as unknown as ExecutionContext, env);
  }

  async function machine(): Promise<{ label: string; login: string }> {
    const me = await owner();
    const m = await machineFor(me.accountId);
    await env.CLOUD_MACHINE!.getByName(m.label).create(m);
    return { label: m.label, login: me.login };
  }

  const gh = (path: string, init: RequestInit = {}) =>
    new Request(`https://api.github.com${path}`, { ...init, headers: { Authorization: "token arakun-cloud", ...(init.headers ?? {}) } });

  it("opens a pull request as gh does: a query by name, then a mutation by node ID", async () => {
    const { label, login } = await machine();
    give("octo", "hello", login, "write");
    const h = await handler(label);
    const query = JSON.stringify({ query: "query($owner: String!, $name: String!) { repository(owner: $owner, name: $name) { id } }", variables: { owner: "octo", name: "hello" } });
    expect((await h.fetch(gh("/graphql", { method: "POST", body: query }))).status).toBe(200);
    const mutation = JSON.stringify({ query: "mutation($input: CreatePullRequestInput!) { createPullRequest(input: $input) { pullRequest { url } } }", variables: { input: {} } });
    expect((await h.fetch(gh("/graphql", { method: "POST", body: mutation }))).status).toBe(200);
    expect(app.api).toEqual([
      { method: "POST", path: "/graphql", auth: "Bearer ghs_1", body: query },
      { method: "POST", path: "/graphql", auth: "Bearer ghs_2", body: mutation },
    ]);
    expect(app.minted.map((t) => t.body.permissions)).toEqual([API_READ, API_WRITE]);
  });

  it("adds the token to a REST request about a repository, and drops gh's own", async () => {
    const { label, login } = await machine();
    give("octo", "hello", login, "read");
    const res = await (await handler(label)).fetch(gh("/repos/octo/hello/commits/abc/check-runs"));
    expect(res.status).toBe(200);
    expect(app.api).toEqual([{ method: "GET", path: "/repos/octo/hello/commits/abc/check-runs", auth: "Bearer ghs_1", body: "" }]);
  });

  it("gets a new token when GitHub ended the one it has, and sends a query again", async () => {
    const { label, login } = await machine();
    give("octo", "hello", login, "write");
    const h = await handler(label);
    app.ended.add("ghs_1");
    const query = JSON.stringify({ query: '{ repository(owner: "octo", name: "hello") { id } }' });
    expect((await h.fetch(gh("/graphql", { method: "POST", body: query }))).status).toBe(200);
    expect(app.api.map((r) => [r.auth, r.body])).toEqual([
      ["Bearer ghs_1", query],
      ["Bearer ghs_2", query],
    ]);
    app.ended.add("ghs_2");
    expect((await h.fetch(gh("/repos/octo/hello/pulls"))).status).toBe(200);
    // A REST change is sent once: its body is not kept.
    app.ended.add("ghs_4");
    const comment = () => h.fetch(gh("/repos/octo/hello/issues/1/comments", { method: "POST", body: "{}" }));
    expect((await comment()).status).toBe(401);
    expect((await comment()).status).toBe(200);
  });

  it("passes a request about no repository, or a public one without the app, on with no token", async () => {
    const { label } = await machine();
    const h = await handler(label);
    expect((await h.fetch(gh("/rate_limit"))).status).toBe(200);
    expect((await h.fetch(gh("/repos/octo/open/releases"))).status).toBe(200);
    expect(app.api.map((r) => [r.path, r.auth])).toEqual([
      ["/rate_limit", null],
      ["/repos/octo/open/releases", null],
    ]);
    expect(app.minted).toEqual([]);
  });

  it("refuses in JSON gh prints: an unclear repository, a change it cannot place, a change the owner may not make", async () => {
    const { label, login } = await machine();
    give("octo", "hello", login, "read");
    const h = await handler(label);
    const two = await h.fetch(gh("/graphql", { method: "POST", body: JSON.stringify({ query: '{ a: repository(owner: "o", name: "a") { id } b: repository(owner: "o", name: "b") { id } }' }) }));
    expect(two.status).toBe(403);
    expect(await two.json()).toEqual({ message: UNCLEAR_REPO.trim() });
    const none = await h.fetch(gh("/graphql", { method: "POST", body: JSON.stringify({ query: "mutation { addComment(input: {}) { clientMutationId } }" }) }));
    expect(await none.json()).toEqual({ message: NO_RECENT_REPO.trim() });
    const change = await h.fetch(gh("/repos/octo/hello/issues/1/comments", { method: "POST", body: "{}" }));
    expect(change.status).toBe(403);
    expect(((await change.json()) as { message: string }).message).toContain("will not change octo/hello");
    expect(app.api).toEqual([]);
  });

  it("goes to GitHub's own hosts only", async () => {
    const { label } = await machine();
    const res = await (await handler(label)).fetch(new Request("https://uploads.github.com/repos/octo/hello/releases/1/assets"));
    expect(res.status).toBe(421);
  });
});

describe("connecting GitHub in the setup of a cloud environment", () => {
  const INSTALLED = "/cloud/github/installed";

  /// An account with the `cloud` flag, signed in with GitHub.
  async function me(): Promise<{ session: string; accountId: number; githubId: number; login: string }> {
    const o = await owner();
    return { ...o, session: (await signIn(o.githubId, o.login)).session };
  }

  async function connected(session: string): Promise<boolean> {
    const res = await call("GET", "/cloud/github", as(session));
    expect(res.status).toBe(200);
    return (await res.json<{ connected: boolean }>()).connected;
  }

  /// The `state` of a new install link.
  async function link(session: string): Promise<string> {
    const res = await call("POST", "/cloud/github/connect", as(session));
    expect(res.status).toBe(200);
    const url = new URL((await res.json<{ url: string }>()).url);
    expect(url.origin + url.pathname).toBe(installUrl(env));
    return url.searchParams.get("state")!;
  }

  async function back(state: string, id: number | string, more = ""): Promise<string> {
    const res = await call("GET", `${INSTALLED}?installation_id=${id}&setup_action=install&state=${state}${more}`);
    expect(res.status).toBe(200);
    expect(res.headers.get("Content-Type")).toContain("text/html");
    return res.text();
  }

  it("sees an install on the owner's own GitHub account without the way back", async () => {
    const o = await me();
    expect(await connected(o.session)).toBe(false);
    app.installs.set(501, { account: { id: o.githubId, login: o.login }, repos: [] });
    expect(await connected(o.session)).toBe(true);
    // Suspended on GitHub, it gives no access.
    app.installs.get(501)!.suspended = true;
    expect(await connected(o.session)).toBe(false);
  });

  it("does not take the install of whoever has the owner's old login now", async () => {
    const o = await me();
    app.installs.set(502, { account: { id: o.githubId + 1_000_000, login: o.login }, repos: [] });
    expect(await connected(o.session)).toBe(false);
  });

  it("keeps an install on an organization where the owner can write, until it is removed", async () => {
    const o = await me();
    app.installs.set(503, { account: { id: 9, login: "octo-org" }, repos: ["octo-org/app"] });
    give("octo-org", "app", o.login, "admin", 503);
    expect(await back(await link(o.session), 503)).toContain("GitHub is connected");
    expect(await connected(o.session)).toBe(true);
    // The token that checked it is for metadata only, and ended.
    expect(app.minted[0]!.body).toEqual({ permissions: { metadata: "read" } });
    expect(app.revoked).toEqual(["ghs_1"]);
    app.installs.delete(503);
    expect(await connected(o.session)).toBe(false);
    expect(await env.DB.prepare("SELECT installation_id FROM cloud_github WHERE account_id = ?").bind(o.accountId).first("installation_id")).toBeNull();
  });

  it("refuses an install the owner cannot write to, whatever ID the address names", async () => {
    const o = await me();
    app.installs.set(504, { account: { id: 9, login: "octo-org" }, repos: ["octo-org/public"] });
    give("octo-org", "public", o.login, "read", 504);
    const said = await back(await link(o.session), 504);
    expect(said).toContain("did not connect");
    // It does not say whose the installation is.
    expect(said).not.toContain("octo-org");
    expect(app.revoked).toEqual(["ghs_1"]);
    expect(await connected(o.session)).toBe(false);
  });

  it("takes a link once, for an hour, and only the newest", async () => {
    const o = await me();
    app.installs.set(505, { account: { id: 9, login: "octo-org" }, repos: ["octo-org/app"] });
    give("octo-org", "app", o.login, "write", 505);
    const old = await link(o.session);
    const state = await link(o.session);
    await back(old, 505);
    await back("x".repeat(43), 505);
    await back("<script>", "<script>");
    expect(app.looked).toBe(0);
    await env.DB.prepare("UPDATE cloud_github SET state_until = 1").run();
    await back(state, 505);
    expect(app.looked).toBe(0);
    const fresh = await link(o.session);
    await back(fresh, 505);
    expect(app.looked).toBe(1);
    await back(fresh, 505);
    expect(app.looked).toBe(1);
  });

  it("never shows what the address says, and says when an owner has to approve", async () => {
    expect(await back("<script>", "<script>", "&setup_action=<script>")).not.toContain("<script>");
    const res = await call("GET", `${INSTALLED}?setup_action=request`);
    expect(await res.text()).toContain("asked an owner of the organization");
  });

  it("says so when GitHub does not answer, and does not call that not connected", async () => {
    const o = await me();
    const state = await link(o.session);
    app.down = true;
    expect(await back(state, 506)).toContain("could not check");
    expect((await call("GET", "/cloud/github", as(o.session))).status).toBe(502);
  });

  it("is for an account with cloud access and a GitHub account", async () => {
    expect((await call("GET", "/cloud/github")).status).toBe(401);
    const without = await signIn(nextId++, "no-flag");
    expect((await call("GET", "/cloud/github", as(without.session))).status).toBe(403);
    const mail = await signInByEmail("cloud@example.com");
    await call("PUT", `/admin/users/${mail.account_id}/flags/${CLOUD_FLAG}`, ADMIN);
    const refused = await call("POST", "/cloud/github/connect", as(mail.session));
    expect(refused.status).toBe(403);
    expect(await refused.json()).toEqual({ error: "github required" });
  });

  it("goes with the account", async () => {
    const o = await me();
    await link(o.session);
    await env.DB.prepare("DELETE FROM accounts WHERE id = ?").bind(o.accountId).run();
    expect(await env.DB.prepare("SELECT COUNT(*) AS n FROM cloud_github").first<number>("n")).toBe(0);
  });
});
