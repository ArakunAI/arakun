// The phone page's addresses were hashes (`#/s/<id>`, `#/inbox`, and before
// that `#s=<id>`), because neither server answered an unknown path with the
// page. Bookmarks, home-screen apps and notices still open them; this is the
// path each one is now.

const SAME = new Set(["/signin", "/computers", "/new", "/usage", "/settings", "/pair"]);

/** The path for an old `hash`, or null when it is not one of the page's. */
export function pathOfOldAddress(hash: string): string | null {
  const old = /^#s=([^/&]+)$/.exec(hash);
  if (old) return `/s/${old[1]}`;
  if (!hash.startsWith("#/")) return null;
  const [path, query = ""] = hash.slice(1).split("?");
  const search = query ? `?${query}` : "";
  if (/^\/s\/[^/]+$/.test(path)) return path + search;
  if (SAME.has(path)) return path + search;
  // The list (`/inbox`, `/sessions`), and the screens that are part of the
  // start now (`/moved`, `/fatal`) or of the list (`/offline`).
  return "/";
}
