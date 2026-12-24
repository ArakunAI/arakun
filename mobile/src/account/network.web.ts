import type { Request, Send } from "./client";

/**
 * The page's one way out. Its session is the account host's HttpOnly cookie,
 * which this script never sees, so the client's placeholder `Authorization`
 * header is dropped and the browser sends the cookie instead, to this page's
 * own origin and nowhere else.
 */
export const overNetwork: Send = async (r: Request) => {
  const url = new URL(r.url);
  if (url.origin !== location.origin) throw new Error(`${url.origin} is not this page's server`);
  const headers = { ...r.headers };
  delete headers.Authorization;
  const abort = new AbortController();
  const wait = r.wait ?? 30_000;
  const timer = setTimeout(() => abort.abort(new Error(`no answer in ${wait / 1000} seconds`)), wait);
  try {
    const res = await fetch(url.href, {
      method: r.method,
      headers,
      body: r.body,
      redirect: r.redirect,
      credentials: "same-origin",
      cache: r.cache,
      signal: abort.signal,
    });
    return { status: res.status, text: await res.text() };
  } finally {
    clearTimeout(timer);
  }
};
