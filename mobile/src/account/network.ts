import { fetch } from "expo/fetch";

import type { Request, Send } from "./client";

/**
 * The one way out for everything that carries the session or GitHub's token.
 * No redirect is followed: one would send the body again, a token in it, to
 * wherever the answer pointed. No cookie is sent or kept, and nothing is
 * cached; the account host also marks every answer `no-store`.
 */
export const overNetwork: Send = async (r: Request) => {
  // A timer, not AbortSignal.timeout, which not every engine has.
  const abort = new AbortController();
  const wait = r.wait ?? 30_000;
  const timer = setTimeout(() => abort.abort(new Error(`no answer in ${wait / 1000} seconds`)), wait);
  try {
    const res = await fetch(r.url, {
      method: r.method,
      headers: r.headers,
      body: r.body,
      redirect: r.redirect,
      credentials: r.credentials,
      cache: r.cache,
      signal: abort.signal,
    } as RequestInit);
    return { status: res.status, text: await res.text() };
  } finally {
    clearTimeout(timer);
  }
};
