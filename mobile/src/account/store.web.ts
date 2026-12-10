import type { SessionStore } from "./session";

// The page never holds a session it can read: the account host keeps it in
// an HttpOnly cookie and relay.js signs in through that. So nothing is kept
// here, and a sign-in through this client could not be kept either.
export const secureSessionStore: SessionStore = {
  async load() {
    return null;
  },
  async save(value) {
    return value === null;
  },
};

// The page keeps the computer picked last itself (src/lib/account.ts).
export const pickedComputerStore: SessionStore = {
  async load() {
    return null;
  },
  async save() {
    return true;
  },
};

// The page's notices come through its service worker, with keys the browser keeps.
export const pushKeysStore: SessionStore = {
  async load() {
    return null;
  },
  async save(value) {
    return value === null;
  },
};

// The page asks its browser's permission instead.
export const noticeWantStore: SessionStore = {
  async load() {
    return null;
  },
  async save() {
    return true;
  },
};

// The page sends no crash reports.
export const crashConsentStore: SessionStore = {
  async load() {
    return "0";
  },
  async save() {
    return true;
  },
};
