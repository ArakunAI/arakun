// SPDX-License-Identifier: AGPL-3.0-only
// A static server for the repository's artifacts, the way the Artifacts tab
// serves a project's: the pages of ../artifacts at the root, the kit at
// /_kit/kit.js, and this folder's test pages under /tests/.
//
//   node tools/serve.mjs [port]      (default 4173)

import { createReadStream } from "node:fs";
import { readdir, stat } from "node:fs/promises";
import { createServer } from "node:http";
import { extname, join, normalize, sep } from "node:path";
import { fileURLToPath } from "node:url";

const kit = fileURLToPath(new URL("..", import.meta.url));
const pages = fileURLToPath(new URL("../../artifacts", import.meta.url));
const port = Number(process.argv[2] ?? process.env.PORT ?? 4173);
const TYPES = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json",
  ".svg": "image/svg+xml",
  ".png": "image/png",
};

createServer(async (req, res) => {
  let path = decodeURIComponent(new URL(req.url, "http://x").pathname);
  if (path === "/") {
    const names = (await readdir(pages)).filter((n) => n.endsWith(".html")).sort();
    const links = names.map((n) => `<li><a href="${n}">${n}</a></li>`).join("");
    res.writeHead(200, { "content-type": TYPES[".html"], "cache-control": "no-store" });
    res.end(`<!doctype html><meta charset="utf-8"><title>artifacts/</title><ul>${links}</ul>`);
    return;
  }
  let root = pages;
  if (path === "/_kit/kit.js") [root, path] = [kit, "/dist/kit.js"];
  else if (path.startsWith("/tests/")) root = kit;
  const file = normalize(join(root, path));
  // Nothing above the folder.
  if (!file.startsWith(root.endsWith(sep) ? root : root + sep)) {
    res.writeHead(403).end();
    return;
  }
  try {
    if (!(await stat(file)).isFile()) throw new Error("not a file");
    res.writeHead(200, { "content-type": TYPES[extname(file)] ?? "application/octet-stream", "cache-control": "no-store" });
    createReadStream(file).pipe(res);
  } catch {
    res.writeHead(404, { "content-type": "text/plain" }).end("not found");
  }
}).listen(port, "127.0.0.1", () => {
  console.log(`http://127.0.0.1:${port}/  (artifacts/; the kit is at /_kit/kit.js)`);
});
