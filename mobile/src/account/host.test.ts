// Where the native app signs in, and where its session may go: the same
// cases ios/ArakunKit/Tests/ArakunKitTests/AccountTests.swift checks.
import { ACCOUNT_HOST, canonical, carriesSessions, sameServer } from "./host";

describe("the canonical form of a host", () => {
  it("gives an arakun.dev host as the arakun.ai one", () => {
    expect(canonical("https://app.arakun.dev")).toBe("https://app.arakun.ai");
    expect(canonical("HTTPS://App.Arakun.DEV:443/")).toBe("https://app.arakun.ai");
    expect(canonical("wss://app.arakun.dev:443")).toBe("wss://app.arakun.ai");
    expect(canonical("app.arakun.dev")).toBe("app.arakun.ai");
    for (const name of ["www", "artifacts", "canvas", "teams", "doop"]) {
      expect(canonical(`https://${name}.arakun.dev`)).toBe(`https://${name}.arakun.ai`);
    }
    expect(canonical("https://arakun.dev/")).toBe("https://arakun.ai");
  });

  it("keeps an arakun.ai host as it is", () => {
    expect(canonical("https://app.arakun.ai")).toBe("https://app.arakun.ai");
    expect(canonical("https://app.arakun.ai:443/")).toBe("https://app.arakun.ai");
    expect(canonical("https://arakun.ai")).toBe("https://arakun.ai");
  });

  it("keeps a path's case", () => {
    expect(canonical("https://artifacts.arakun.dev/AbC")).toBe("https://artifacts.arakun.ai/AbC");
  });

  it("leaves a relay label host on arakun.dev", () => {
    const link = "https://lmx5lt63vsxoyes4.arakun.dev";
    expect(canonical(link)).toBe(link);
    expect(canonical(`${link}/`)).toBe(link);
  });

  it("does not map a lookalike host", () => {
    for (const host of ["https://app.arakun.dev.evil.com", "https://evilarakun.dev", "https://x.app.arakun.dev", "https://app-arakun.dev", "https://app.arakun.devx"]) {
      expect(canonical(host)).toBe(host);
    }
    // A name before `@` is a user, not the host.
    expect(canonical("https://app.arakun.dev@evil.com")).toBe("https://app.arakun.dev@evil.com");
  });

  it("keeps another port or scheme", () => {
    expect(canonical("http://localhost:443")).toBe("http://localhost:443");
    expect(canonical("http://localhost:8787/")).toBe("http://localhost:8787");
  });

  it("takes both names as one server", () => {
    expect(sameServer("https://app.arakun.dev", "https://app.arakun.ai/")).toBe(true);
    expect(sameServer("https://app.arakun.ai", "https://app.arakun.dev")).toBe(true);
    expect(sameServer("https://app.arakun.ai", "https://app.arakun.dev.evil.com")).toBe(false);
  });
});

describe("where a session may go", () => {
  it("goes over https and wss to any host", () => {
    expect(carriesSessions(ACCOUNT_HOST)).toBe(true);
    // Asked where it answers today, and the same server as its arakun.ai name.
    expect(ACCOUNT_HOST).toBe("https://app.arakun.dev");
    expect(sameServer(ACCOUNT_HOST, "https://app.arakun.ai")).toBe(true);
    expect(carriesSessions("wss://app.arakun.ai/machines/x/ws")).toBe(true);
  });

  it("goes over plain http only to this machine", () => {
    for (const local of ["http://localhost:8787", "http://127.0.0.1:8787", "ws://[::1]:8787"]) {
      expect(carriesSessions(local)).toBe(true);
    }
    expect(carriesSessions("http://relay.example")).toBe(false);
    expect(carriesSessions("ws://app.arakun.ai")).toBe(false);
  });

  it("never goes to an address with a user or password in it", () => {
    expect(carriesSessions("https://me@app.arakun.ai")).toBe(false);
    expect(carriesSessions("https://me:pw@app.arakun.ai")).toBe(false);
  });

  it("never goes to something that is not an address", () => {
    for (const bad of ["", "app.arakun.ai", "file:///etc/passwd", "javascript:alert(1)"]) {
      expect(carriesSessions(bad)).toBe(false);
    }
  });
});
