// Regenerates fixtures.txt: where Chromium breaks lines for the same paragraphs the
// `linebreaks` test lays out with lienzo.
//
//   cd crates/lienzo/tests/linebreaks && npm i --no-save playwright && node gen.mjs
//
// Set CHROME to a Chromium binary to use it instead of Playwright's own. The page is
// the one `linebreaks.rs` builds: one <span> per word, so a line starts at each word whose
// top differs from the word before it. The fixtures list the word index of each line start.
import { chromium } from "playwright";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const fonts = resolve(here, "../../fonts");
const TEXT =
  "Habitae reúne en una sola ventana todo lo que tu equipo necesita para vender mejor: propiedades, clientes, contratos y seguimiento, con la claridad de una pantalla que se entiende en cinco segundos y un diseño pensado para trabajar todo el día sin cansarse… ¡Así de fácil! — €1,200 · 25% ≈ 3×4 (ñandú) año 2026";
const WEIGHTS = [400, 600];
const SIZES = [14, 16, 22, 28, 36];
const WIDTHS = [280, 420, 580];
const SPACINGS = [0, -0.025, -0.01, 0.02, 0.05];

// keep in step with `page` in linebreaks.rs
const page = (weight, size, width, ls) => `<!doctype html><meta charset=utf-8><style>
@font-face{font-family:G;src:url("file://${fonts}/Geist[wght].ttf");font-weight:100 900}
*{margin:0;padding:0}
p{font-family:G,sans-serif;font-weight:${weight};font-size:${size}px;letter-spacing:${ls}em;max-width:${width}px;line-height:1.3}
</style><p>${TEXT.split(" ").map((w) => `<span>${w}</span> `).join("")}</p>`;

const browser = await chromium.launch({
  executablePath: process.env.CHROME || undefined,
  args: ["--allow-file-access-from-files"],
});
// one folder per run, so two runs never share the page file
const work = mkdtempSync(resolve(tmpdir(), "lienzo-linebreaks-"));
const file = resolve(work, "page.html");
const tab = await browser.newPage({ viewport: { width: 800, height: 1200 } });
const out = [
  `# text: ${TEXT}`,
  "# family|weight|size|max-width|letter-spacing(em)|word index of each line start",
];
for (const weight of WEIGHTS)
  for (const size of SIZES)
    for (const width of WIDTHS)
      for (const ls of SPACINGS) {
        // a file: page, so the file: font is same-origin
        writeFileSync(file, page(weight, size, width, ls));
        await tab.goto(`file://${file}`);
        await tab.evaluate(() => document.fonts.ready);
        const tops = await tab.evaluate(() =>
          [...document.querySelectorAll("span")].map((s) => s.getBoundingClientRect().y),
        );
        const starts = tops.flatMap((y, i) =>
          i === 0 || Math.abs(y - tops[i - 1]) > 1 ? [i] : [],
        );
        out.push(`Geist|${weight}|${size}|${width}|${ls}|${starts.join(",")}`);
      }
await browser.close();
rmSync(work, { recursive: true });
writeFileSync(resolve(here, "fixtures.txt"), out.join("\n") + "\n");
console.log(`${out.length - 2} cases`);
