import type { SessionStore } from "./session";

/** What the client sends in place of a session the page cannot read; network.web.ts drops it. */
export const COOKIE_SESSION = "cookie";

/**
 * The page never holds a session it can read: the account host keeps it in an
 * HttpOnly cookie, set by its GitHub and email sign-in. So whether there is
 * one is asked of the host: a 401 is none. A host that does not answer counts
 * as signed in, so the screens say it could not be reached, with Try again,
 * rather than ask for a sign-in that may still stand.
 */
export const secureSessionStore: SessionStore = {
  async load() {
    try {
      const res = await fetch("/me", { credentials: "same-origin", cache: "no-store" });
      return res.status === 401 ? null : COOKIE_SESSION;
    } catch {
      return COOKIE_SESSION;
    }
  },
  // Signing out goes to the host (`/auth/logout`), which drops the cookie; a
  // session from the native sign-in is never made here.
  async save(value) {
    return value === null;
  },
};

/** The computer picked last, so the next visit connects to it at once. */
export const PICKED_KEY = "arakun.computer";

export const pickedComputerStore: SessionStore = {
  async load() {
    try {
      return localStorage.getItem(PICKED_KEY);
    } catch {
      return null;
    }
  },
  async save(value) {
    try {
      if (value === null) localStorage.removeItem(PICKED_KEY);
      else localStorage.setItem(PICKED_KEY, value);
      return true;
    } catch {
      return false;
    }
  },
};

/** How each computer's session list is narrowed (src/lib/listPrefs.ts). */
export const LIST_KEY = "arakun.list";

export const listPrefsStore: SessionStore = {
  async load() {
    try {
      return localStorage.getItem(LIST_KEY);
    } catch {
      return null;
    }
  },
  async save(value) {
    try {
      if (value === null) localStorage.removeItem(LIST_KEY);
      else localStorage.setItem(LIST_KEY, value);
      return true;
    } catch {
      return false;
    }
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
