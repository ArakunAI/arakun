// SPDX-License-Identifier: AGPL-3.0-only
// Builds dist/kit.js: one classic script with three.js and the fonts inside.
// `node build.mjs` writes it; `node build.mjs --check` fails when the
// committed file is not what the sources build to.

import { readFile, writeFile, mkdir } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";

const here = (p) => fileURLToPath(new URL(p, import.meta.url));
const pkg = JSON.parse(await readFile(here("package.json"), "utf8"));

const result = await build({
  entryPoints: [here("src/index.js")],
  bundle: true,
  format: "iife",
  minify: true,
  target: "es2022",
  write: false,
  loader: { ".ttf": "base64" },
  define: { KIT_VERSION: JSON.stringify(pkg.version) },
  // three.js keeps its license comment, at the end of the file.
  legalComments: "eof",
  banner: {
    js: `/*! Arakun artifact kit ${pkg.version}. Its own code: AGPL-3.0-only. Bundles three.js (MIT) and the Geist fonts (OFL-1.1). */`,
  },
  logLevel: "warning",
});

let js = result.outputFiles[0].text;

// The Artifacts tab inlines this file in a <script> element, which ends at
// the first "</script" whatever JavaScript thinks. An escaped slash means
// the same in a string, a template and a regular expression.
js = js.replace(/<\/(script)/gi, "<\\/$1");
// "<!--" switches an inline script into a mode where "<script" needs a
// matching end. Nothing should carry one; fail loudly if something starts to.
for (const bad of ["</script", "<!--"]) {
  if (js.toLowerCase().includes(bad)) throw new Error(`the bundle contains "${bad}"`);
}
// A classic script, usable inline: no module syntax may survive.
if (/\bimport\.meta\b|\bimport\(/.test(js)) throw new Error("the bundle uses import.meta or import()");

const out = here("dist/kit.js");
if (process.argv.includes("--check")) {
  const committed = await readFile(out, "utf8").catch(() => "");
  if (committed !== js) {
    console.error("dist/kit.js is stale: run `npm run build` and commit it");
    process.exit(1);
  }
  console.log("dist/kit.js is up to date");
} else {
  await mkdir(here("dist"), { recursive: true });
  await writeFile(out, js);
  console.log(`dist/kit.js ${(js.length / 1024).toFixed(0)} kB`);
}
