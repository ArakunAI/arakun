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
