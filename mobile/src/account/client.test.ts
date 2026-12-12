// The native account client against a host played here: what it sends, to
// where, and what it makes of each answer.
import { AccountClient, AccountError, nextPoll, pollAnswer, SessionToken, type Request, type Send } from "./client";
import { ACCOUNT_HOST, GITHUB_CLIENT_ID } from "./host";

const token = new SessionToken("s3cret-session");

/** A host that gives the same answer to everything and keeps what it was asked. */
function fakeHost(status: number, body = "") {
  const requests: Request[] = [];
  const send: Send = async (r) => {
    requests.push(r);
    return { status, text: body };
  };
  return { requests, client: new AccountClient(ACCOUNT_HOST, send) };
}

const signInBody = JSON.stringify({ session: token.value, session_id: "a1", github_id: 7, login: "octocat" });

describe("the session token", () => {
  it("never shows its value when printed", () => {
    expect(String(token)).toBe("SessionToken(hidden)");
    expect(JSON.stringify({ token })).toBe('{"token":"SessionToken(hidden)"}');
    expect(`${token}`).not.toContain(token.value);
  });
});

describe("a call to the account host", () => {
  it("carries the session in its Authorization header, to the host only", async () => {
    const host = fakeHost(200, JSON.stringify({ github_id: 7, login: "octocat", flags: [], plan: "free", notices: [] }));
    const me = await host.client.me(token);
    expect(me.login).toBe("octocat");
    const r = host.requests[0];
    expect(r.url).toBe(`${ACCOUNT_HOST}/me`);
    expect(r.method).toBe("GET");
    expect(r.headers.Authorization).toBe(`Bearer ${token.value}`);
    expect(r.url).not.toContain(token.value);
  });

  it("is not sent over plain http to another machine", async () => {
    const requests: Request[] = [];
    const client = new AccountClient("http://relay.example", async (r) => {
      requests.push(r);
      return { status: 200, text: "{}" };
    });
    await expect(client.me(token)).rejects.toThrow("must start with https://");
    expect(requests).toEqual([]);
  });

  it("goes over plain http to this machine, for wrangler dev", async () => {
    const requests: Request[] = [];
    const client = new AccountClient("http://localhost:8787/", async (r) => {
      requests.push(r);
      return { status: 204, text: "" };
    });
    await client.logout(token);
    expect(requests[0].url).toBe("http://localhost:8787/auth/logout");
  });

  it("refuses a label or id that could reach another route, unsent", async () => {
    const host = fakeHost(204);
    for (const bad of ["../me", "a/b", "a%2Fb", "", "x".repeat(129)]) {
      await expect(host.client.signOutSession(token, bad)).rejects.toThrow("is not a valid name");
    }
    expect(host.requests).toEqual([]);
    await host.client.signOutSession(token, "a1_B-2");
    expect(host.requests[0].url).toBe(`${ACCOUNT_HOST}/sessions/a1_B-2`);
    expect(host.requests[0].method).toBe("DELETE");
  });

  it("removes a computer by its label, one already gone counting as removed", async () => {
    const gone = fakeHost(404);
    await gone.client.removeMachine(token, "abcdefgh234567ab");
    expect(gone.requests[0].url).toBe(`${ACCOUNT_HOST}/machines/abcdefgh234567ab`);
    expect(gone.requests[0].method).toBe("DELETE");
    expect(gone.requests[0].headers.Authorization).toBe(`Bearer ${token.value}`);
    await expect(fakeHost(500).client.removeMachine(token, "abcdefgh234567ab")).rejects.toThrow("HTTP 500");
    await expect(fakeHost(401).client.removeMachine(token, "abcdefgh234567ab")).rejects.toMatchObject({ kind: "signedOut" });
  });

  it("refuses anything but a computer's label, unsent", async () => {
    const host = fakeHost(204);
    // A label is 16 base32 letters: no capitals, no 0, 1, 8 or 9, nothing that leaves the path.
    for (const bad of ["../me/aaaaaaaaaa", "ABCDEFGH234567AB", "abcdefgh01234567", "abcdefgh234567a", "abcdefgh234567abc", ""]) {
      await expect(host.client.removeMachine(token, bad)).rejects.toThrow("is not a computer's label");
    }
    expect(host.requests).toEqual([]);
  });
});

describe("what the account host's refusals become", () => {
  it("a 401 is a sign-in that no longer holds", async () => {
    await expect(fakeHost(401).client.me(token)).rejects.toMatchObject({ kind: "signedOut" });
    expect(new AccountError("signedOut").message).toBe("The sign-in is no longer valid.");
  });

  it("a blocked account hears the operator's reason", async () => {
    const host = fakeHost(403, JSON.stringify({ error: "blocked", reason: "Too many sign-ins." }));
    const e = await host.client.me(token).catch((x) => x);
    expect(e).toMatchObject({ kind: "blocked", detail: "Too many sign-ins." });
    expect(e.message).toBe("This GitHub account is blocked from the relay. Too many sign-ins.");
    expect(new AccountError("blocked").message).toBe("This GitHub account is blocked from the relay.");
  });

  it("too many requests and the server's own words", async () => {
    await expect(fakeHost(429).client.me(token)).rejects.toThrow("The server answered: too many requests; try again in a minute.");
    await expect(fakeHost(500, JSON.stringify({ error: "internal error" })).client.me(token)).rejects.toThrow("The server answered: internal error.");
    await expect(fakeHost(502, "<html>").client.me(token)).rejects.toThrow("The server answered: HTTP 502.");
  });

  it("an answer that is not what was asked for", async () => {
    await expect(fakeHost(200, "<html>").client.me(token)).rejects.toThrow("The server answered: an answer that could not be read.");
  });

  it("no answer at all", async () => {
    const client = new AccountClient(ACCOUNT_HOST, async () => {
      throw new TypeError("Network request failed");
    });
    const e = await client.me(token).catch((x) => x);
    expect(e).toMatchObject({ kind: "unreachable" });
    expect(e.message).toBe("Could not reach the server (Network request failed).");
  });
});

describe("signing in", () => {
  it("trades GitHub's token for a session, saying what device it is", async () => {
    const host = fakeHost(200, signInBody);
    const signed = await host.client.signInWithGitHub("gho_x", "  Rik's iPhone  ", "ios");
    expect(signed.session.value).toBe(token.value);
    expect(signed).toMatchObject({ sessionId: "a1", githubId: 7, login: "octocat" });
    const r = host.requests[0];
    expect(r.url).toBe(`${ACCOUNT_HOST}/auth/github`);
    expect(r.headers.Authorization).toBeUndefined();
    expect(JSON.parse(r.body!)).toEqual({ access_token: "gho_x", kind: "ios", name: "Rik's iPhone" });
  });

  it("takes a 401 there as GitHub's token, not a stale sign-in", async () => {
    await expect(fakeHost(401).client.signInWithGitHub("gho_x", "p", "ios")).rejects.toThrow("GitHub did not accept the sign-in. Try again.");
  });

  it("keeps a device name to 100 characters, and leaves out an empty one", async () => {
    const host = fakeHost(200, signInBody);
    await host.client.signInWithGitHub("gho_x", "n".repeat(150), "android");
    await host.client.signInWithGitHub("gho_x", "   ", "android");
    expect(JSON.parse(host.requests[0].body!).name).toHaveLength(100);
    expect(JSON.parse(host.requests[1].body!)).toEqual({ access_token: "gho_x", kind: "android" });
  });

  it("asks for a mailed code, and trades it without its spaces", async () => {
    const host = fakeHost(200, signInBody);
    await host.client.sendEmailCode("  rik@example.com ");
    await host.client.signInWithEmail("rik@example.com", "123 456", "p", "ios");
    expect(host.requests[0].url).toBe(`${ACCOUNT_HOST}/auth/email`);
    expect(JSON.parse(host.requests[0].body!)).toEqual({ email: "rik@example.com" });
    expect(host.requests[1].url).toBe(`${ACCOUNT_HOST}/auth/email/verify`);
    expect(JSON.parse(host.requests[1].body!)).toEqual({ email: "rik@example.com", code: "123456", kind: "ios", name: "p" });
  });

  it("says a wrong code in the server's words, or its own", async () => {
    await expect(fakeHost(401, JSON.stringify({ error: "That code is not right." })).client.signInWithEmail("a@b.c", "1", "p", "ios")).rejects.toThrow(
      "The server answered: That code is not right.",
    );
    await expect(fakeHost(401).client.signInWithEmail("a@b.c", "1", "p", "ios")).rejects.toThrow("the code is wrong or has run out; ask for a new one");
  });
});

describe("GitHub's device flow", () => {
  it("takes the desktop's OAuth App on the default host, else the host's own", async () => {
    expect(await fakeHost(500).client.clientId()).toBe(GITHUB_CLIENT_ID);
    const other = new AccountClient("https://relay.example", async () => ({ status: 200, text: JSON.stringify({ github_client_id: "Ov23other" }) }));
    expect(await other.clientId()).toBe("Ov23other");
    const none = new AccountClient("https://relay.example", async () => ({ status: 200, text: "{}" }));
    await expect(none.clientId()).rejects.toThrow("sign-in is not set up on this server");
  });

  it("asks GitHub for a code with the client id and scope as a form", async () => {
    const host = fakeHost(200, JSON.stringify({ device_code: "dc", user_code: "ABCD-1234", verification_uri: "https://github.com/login/device", expires_in: 900, interval: 0 }));
    const code = await host.client.startDeviceFlow("Ov23abc");
    expect(code).toEqual({ userCode: "ABCD-1234", verificationUri: "https://github.com/login/device", deviceCode: "dc", interval: 1, expiresIn: 900 });
    const r = host.requests[0];
    expect(r.url).toBe("https://github.com/login/device/code");
    expect(r.body).toBe("client_id=Ov23abc&scope=user%3Aemail");
    expect(r.headers["Content-Type"]).toBe("application/x-www-form-urlencoded");
  });

  it("keeps GitHub's pace while polling", () => {
    expect(nextPoll({ error: "authorization_pending" }, 5)).toEqual({ wait: 5 });
    expect(nextPoll({ error: "slow_down" }, 5)).toEqual({ wait: 10 });
    expect(nextPoll({ error: "slow_down", interval: 15 }, 5)).toEqual({ wait: 15 });
    expect(nextPoll({ error: "slow_down", interval: 3 }, 5)).toEqual({ wait: 10 });
    expect(nextPoll({ access_token: "gho_x" }, 5)).toEqual({ token: "gho_x" });
    expect(nextPoll({ error: "expired_token" }, 5)).toEqual({ expired: true });
    expect(nextPoll({ error: "access_denied" }, 5)).toEqual({ denied: true });
    expect(nextPoll({ error: "incorrect_device_code", error_description: "The device_code provided is not valid." }, 5)).toEqual({
      failed: "The device_code provided is not valid.",
    });
    expect(nextPoll({ error: "odd" }, 5)).toEqual({ failed: "GitHub answered odd." });
    expect(nextPoll({}, 5)).toEqual({ failed: "GitHub sent neither a token nor an error." });
  });

  it("asks again at the same pace when GitHub itself is in trouble", () => {
    expect(pollAnswer(503, "", 5)).toEqual({ wait: 5 });
    expect(() => pollAnswer(200, "<html>", 5)).toThrow("an answer that could not be read");
    expect(() => pollAnswer(400, JSON.stringify({ error_description: "Bad client." }), 5)).toThrow("Bad client.");
  });
});

describe("the request on the wire", () => {
  it("follows no redirect and keeps no cookie or cache", async () => {
    const host = fakeHost(200, signInBody);
    await host.client.signInWithGitHub("gho_x", "p", "ios");
    await host.client.startDeviceFlow("Ov23abc").catch(() => {});
    for (const r of host.requests) {
      expect(r).toMatchObject({ redirect: "error", credentials: "omit", cache: "no-store" });
    }
  });
});

describe("waiting for GitHub", () => {
  const code = { userCode: "ABCD-1234", verificationUri: "https://github.com/login/device", deviceCode: "dc", interval: 5, expiresIn: 900 };

  /** A client whose polls answer from `answers` in turn, on a clock that only moves when it sleeps. */
  function polled(answers: (() => { status: number; text: string })[]) {
    let at = 0;
    const slept: number[] = [];
    const client = new AccountClient(ACCOUNT_HOST, async () => answers.shift()!());
    const clock = {
      sleep: async (s: number) => {
        slept.push(s);
        at += s;
      },
      now: () => at,
    };
    return { client, slept, clock };
  }
  const answer = (o: object) => () => ({ status: 200, text: JSON.stringify(o) });

  it("waits first, keeps GitHub's pace, and gives the token", async () => {
    const p = polled([answer({ error: "authorization_pending" }), answer({ error: "slow_down" }), answer({ access_token: "gho_x" })]);
    expect(await p.client.waitForToken("Ov23", code, { ...p.clock, cancelled: () => false })).toBe("gho_x");
    expect(p.slept).toEqual([5, 5, 10]);
  });

  it("goes on through a moment without network", async () => {
    const offline = () => {
      throw new TypeError("offline");
    };
    const p = polled([offline, answer({ access_token: "gho_x" })]);
    expect(await p.client.waitForToken("Ov23", code, { ...p.clock, cancelled: () => false })).toBe("gho_x");
  });

  it("stops when the code runs out, is turned down, or the person cancels", async () => {
    const short = { ...code, expiresIn: 8 };
    const pending = polled([answer({ error: "authorization_pending" }), answer({ error: "authorization_pending" })]);
    await expect(pending.client.waitForToken("Ov23", short, { ...pending.clock, cancelled: () => false })).rejects.toThrow(
      "the code ran out before it was entered on GitHub",
    );
    const denied = polled([answer({ error: "access_denied" })]);
    await expect(denied.client.waitForToken("Ov23", code, { ...denied.clock, cancelled: () => false })).rejects.toThrow("the sign-in was turned down on GitHub");
    const left = polled([answer({ access_token: "gho_x" })]);
    await expect(left.client.waitForToken("Ov23", code, { ...left.clock, cancelled: () => true })).rejects.toMatchObject({ kind: "cancelled" });
  });
});

describe("cloud environments", () => {
  it("are nothing to show without access or where none are set up, and a 401 is a sign-in gone", async () => {
    for (const status of [403, 503]) expect(await fakeHost(status).client.cloudMachines(token)).toBeNull();
    await expect(fakeHost(401).client.cloudUsage(token)).rejects.toMatchObject({ kind: "signedOut" });
    const host = fakeHost(200, "[]");
    expect(await host.client.cloudMachines(token)).toEqual([]);
    expect(host.requests[0].headers.Authorization).toBe(`Bearer ${token.value}`);
  });

  it("say the service's reason when a change is refused, or what failed when it gives none", async () => {
    await expect(fakeHost(400, JSON.stringify({ error: "expected a run limit" })).client.setRunLimit(token, "abcdefghijklmnop", 5)).rejects.toThrow(
      /^expected a run limit$/,
    );
    await expect(fakeHost(403, JSON.stringify({ error: "github required" })).client.makeCloudMachine(token)).rejects.toThrow(/need a GitHub account linked/);
    await expect(fakeHost(500).client.cloudAction(token, "abcdefghijklmnop", "wake")).rejects.toThrow(/^Could not wake it\. Try again\.$/);
  });

  it("wake a cloud environment for a task, and tell a refusal from a computer that is none", async () => {
    const host = fakeHost(200, "{}");
    expect(await host.client.wakeCloud(token, "abcdefghijklmnop")).toEqual({ woke: true });
    expect(host.requests.map((r) => `${r.method} ${new URL(r.url).pathname}`)).toEqual(["POST /cloud/machines/abcdefghijklmnop/wake"]);
    expect(await fakeHost(404, JSON.stringify({ error: "no such cloud machine" })).client.wakeCloud(token, "abcdefghijklmnop")).toEqual({ none: true });
    const busy = "Could not check how often this account starts cloud environments. Try again.";
    expect(await fakeHost(503, JSON.stringify({ error: busy })).client.wakeCloud(token, "abcdefghijklmnop")).toEqual({ refused: busy });
    const used = "This month's 20 cloud hours are used up.";
    expect(await fakeHost(403, JSON.stringify({ error: used, limit: "month" })).client.wakeCloud(token, "abcdefghijklmnop")).toEqual({ refused: used });
    expect(await fakeHost(429).client.wakeCloud(token, "abcdefghijklmnop")).toEqual({ refused: "Could not wake it. Try again." });
    await expect(fakeHost(401).client.wakeCloud(token, "abcdefghijklmnop")).rejects.toMatchObject({ kind: "signedOut" });
  });

  it("send each change where the service takes it", async () => {
    const host = fakeHost(204);
    await host.client.cloudAction(token, "abcdefghijklmnop", "sleep");
    await host.client.cloudAction(token, "abcdefghijklmnop", "remove");
    await host.client.setRunLimit(token, "abcdefghijklmnop", null);
    await host.client.askCloudAccess(token, "", "2026-12-03");
    expect(host.requests.map((r) => `${r.method} ${new URL(r.url).pathname} ${r.body ?? ""}`)).toEqual([
      "POST /cloud/machines/abcdefghijklmnop/sleep ",
      "DELETE /cloud/machines/abcdefghijklmnop ",
      'PUT /cloud/machines/abcdefghijklmnop/run-limit {"minutes":null}',
      'POST /cloud/access {"terms":"2026-12-03"}',
    ]);
    await expect(host.client.cloudAction(token, "../me", "wake")).rejects.toThrow("is not a valid name");
  });
});
