// SPDX-License-Identifier: AGPL-3.0-only
// Looks at the repository's artifacts in a real browser, headless: runs a
// list of jobs and writes PNGs. Playwright is not a dependency of the kit; point PLAYWRIGHT at
// a folder that has it (`npm i playwright` anywhere):
//
//   node tools/serve.mjs &
//   PLAYWRIGHT=/path/to/node_modules/playwright node tools/shoot.mjs < jobs.json
//
// A job is `{ page, out, capture }` (a PNG from `arakun.capture(capture)`) or
// `{ page, out, screenshot: true }` (the page as shown, bar and all), with
// optional `query`, `viewport: [w, h]`, `scale`, `media: "reduce"`, `url` (a
// full address instead of an artifact's name), `before` (JavaScript run in the page
// first), `drag: [[x0, y0], [x1, y1]]`, `wheel: [x, y, delta]`, `print` (an
// expression whose value is logged) and `wait` (milliseconds). `svg: true`
// saves `arakun.current.svg()` and a PNG of it; `animated: { fps, at: [..] }`
// saves `arakun.current.animatedSvg()` and a PNG of it at each of those
// seconds; `twice: true` captures two times and fails when the pictures
// differ. For the kinds that are pages: `full: true` (the whole page, not
// only the window), `keys: ["ArrowRight"]` (pressed in order), `hover: [x, y]`,
// `click: [x, y]`, `pdf: true` (the print, written to `out`, with its page
// count printed) and `chart: "svg"` or `"png"` (the first chart's own export;
// the SVG also as a PNG of how a browser draws it). Console errors and
// `arakun.errors` are printed; any of them makes the exit code 1.
// `SHOOT_WEBGL=0` starts the browser without WebGL, to see what a machine with
// no GPU shows.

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
  args:
    process.env.SHOOT_WEBGL === "0"
      ? ["--disable-gpu", "--disable-3d-apis"]
      : ["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"],
});
let failed = false;
const pages = new Map();

async function open(job) {
  const [w, h] = job.viewport ?? [1280, 800];
  const key = JSON.stringify([job.url ?? job.page, job.query ?? "", w, h, job.scale ?? 1, job.media ?? ""]);
  if (pages.has(key)) return pages.get(key);
  // One page at a time: a dozen scenes playing at once in software WebGL
  // leave no time for the one being looked at.
  for (const old of pages.values()) await old.context().close();
  pages.clear();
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
  await page.goto(job.url ?? `${base}/${job.page}.html${job.query ? `?${job.query}` : ""}`);
  await page.evaluate(() => arakun.ready);
  pages.set(key, page);
  return page;
}

for (const job of jobs) {
  const page = await open(job);
  if (job.before) await page.evaluate(job.before);
  if (job.drag) {
    const [[x0, y0], [x1, y1]] = job.drag;
    await page.mouse.move(x0, y0);
    await page.mouse.down();
    await page.mouse.move((x0 + x1) / 2, (y0 + y1) / 2, { steps: 4 });
    await page.mouse.move(x1, y1, { steps: 4 });
    await page.mouse.up();
  }
  if (job.wheel) {
    await page.mouse.move(job.wheel[0], job.wheel[1]);
    await page.mouse.wheel(0, job.wheel[2]);
  }
  for (const key of job.keys ?? []) await page.keyboard.press(key);
  if (job.hover) await page.mouse.move(job.hover[0], job.hover[1]);
  if (job.click) await page.mouse.click(job.click[0], job.click[1]);
  if (job.wait) await page.waitForTimeout(job.wait);
  if (job.print) console.log(`${job.page}: ${job.print} = ${JSON.stringify(await page.evaluate(job.print))}`);
  if (!job.out) continue;
  await mkdir(dirname(job.out), { recursive: true });
  if (job.svg) {
    // The vector export, and how a browser draws it.
    const svg = await page.evaluate(() => arakun.current.svg());
    await writeFile(job.out, svg);
    const viewer = await page.context().newPage();
    await viewer.setContent(`<body style="margin:0">${svg}</body>`);
    await viewer.locator("svg").screenshot({ path: `${job.out}.png` });
    await viewer.close();
  } else if (job.pdf) {
    // The browser's own print, as Save as PDF gives it.
    const pdf = await page.pdf({ path: job.out, preferCSSPageSize: true, printBackground: true });
    console.log(`${job.page}: ${(pdf.toString("latin1").match(/\/Type\s*\/Page[^s]/g) ?? []).length} pages`);
  } else if (job.chart === "svg") {
    const svg = await page.evaluate(() => document.querySelector(".ak-chart").svg());
    await writeFile(job.out, svg);
    // Drawn again with nothing of the page around it: no style sheet, no variables.
    const viewer = await page.context().newPage();
    await viewer.setContent(`<body style="margin:0">${svg}</body>`);
    await viewer.locator("svg").screenshot({ path: `${job.out}.png` });
    await viewer.close();
  } else if (job.chart === "png") {
    const url = await page.evaluate(() => document.querySelector(".ak-chart").png({ width: 1600 }));
    await writeFile(job.out, Buffer.from(url.split(",")[1], "base64"));
  } else if (job.animated) {
    // The animated export, and how a browser draws it at a few moments.
    const svg = await page.evaluate((o) => arakun.current.animatedSvg(o), job.animated);
    await writeFile(job.out, svg);
    const viewer = await page.context().newPage();
    await viewer.setContent(`<body style="margin:0">${svg}</body>`);
    for (const at of job.animated.at ?? [0]) {
      await viewer.evaluate((s) => {
        const el = document.querySelector("svg");
        el.pauseAnimations();
        el.setCurrentTime(s);
      }, at);
      await viewer.locator("svg").screenshot({ path: `${job.out}.${at}.png` });
    }
    await viewer.close();
  } else if (job.capture) {
    const url = await page.evaluate((o) => arakun.capture(o), job.capture);
    if (job.twice && url !== (await page.evaluate((o) => arakun.capture(o), job.capture))) {
      failed = true;
      console.error(`${job.page}: two captures with the same arguments differ`);
    }
    await writeFile(job.out, Buffer.from(url.split(",")[1], "base64"));
  } else {
    await page.screenshot({ path: job.out, fullPage: Boolean(job.full) });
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
