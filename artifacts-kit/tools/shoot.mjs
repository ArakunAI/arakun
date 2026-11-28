// SPDX-License-Identifier: AGPL-3.0-only
// Looks at the examples in a real browser, headless: runs a list of jobs and
// writes PNGs. Playwright is not a dependency of the kit; point PLAYWRIGHT at
// a folder that has it (`npm i playwright` anywhere):
//
//   node tools/serve.mjs &
//   PLAYWRIGHT=/path/to/node_modules/playwright node tools/shoot.mjs < jobs.json
//
// A job is `{ page, out, capture }` (a PNG from `arakun.capture(capture)`) or
// `{ page, out, screenshot: true }` (the page as shown, bar and all), with
// optional `query`, `viewport: [w, h]`, `scale`, `before` (JavaScript run in
// the page first) and `wait` (milliseconds). Console errors and
// `arakun.errors` are printed; any of them makes the exit code 1.

import { mkdir, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { dirname } from "node:path";

const base = process.env.SHOOT_BASE ?? "http://127.0.0.1:4173";
const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT ?? "playwright");

let input = "";
for await (const chunk of process.stdin) input += chunk;
const jobs = JSON.parse(input);

// SwiftShader: WebGL without a GPU, as on a build machine.
const browser = await chromium.launch({
  args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"],
});
let failed = false;
const pages = new Map();

async function open(job) {
  const [w, h] = job.viewport ?? [1280, 800];
  const key = JSON.stringify([job.page, job.query ?? "", w, h, job.scale ?? 1, job.media ?? ""]);
  if (pages.has(key)) return pages.get(key);
  const context = await browser.newContext({
    viewport: { width: w, height: h },
    deviceScaleFactor: job.scale ?? 1,
    reducedMotion: job.media === "reduce" ? "reduce" : "no-preference",
    acceptDownloads: true,
  });
  const page = await context.newPage();
  const complain = (text) => {
    failed = true;
    console.error(`${job.page}: ${text}`);
  };
  page.on("console", (m) => m.type() === "error" && complain(m.text()));
  page.on("pageerror", (e) => complain(e.message));
  await page.goto(`${base}/examples/${job.page}.html${job.query ? `?${job.query}` : ""}`);
  await page.evaluate(() => arakun.ready);
  pages.set(key, page);
  return page;
}

for (const job of jobs) {
  const page = await open(job);
  if (job.before) await page.evaluate(job.before);
  if (job.wait) await page.waitForTimeout(job.wait);
  await mkdir(dirname(job.out), { recursive: true });
  if (job.capture) {
    const url = await page.evaluate((o) => arakun.capture(o), job.capture);
    await writeFile(job.out, Buffer.from(url.split(",")[1], "base64"));
  } else {
    await page.screenshot({ path: job.out });
  }
  const errors = await page.evaluate(() => arakun.errors);
  if (errors.length && !job.expectErrors) {
    failed = true;
    console.error(`${job.page}: arakun.errors = ${JSON.stringify(errors)}`);
  }
  console.log(job.out);
}
await browser.close();
process.exit(failed ? 1 : 0);
