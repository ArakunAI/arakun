// SPDX-License-Identifier: AGPL-3.0-only
// The pure parts of charts, documents and slides: no browser.

import assert from "node:assert/strict";
import { test } from "node:test";

import { chartVariables, seriesColors, SLOT_COUNT } from "../src/chart/colors.js";
import { LOOKS } from "../src/looks.js";
import { arcPath, areaPath, bandAt, barPath, extent, fitLabels, flow, foldSlices, linePath, pieSlices, stack, truncate, wrapLines } from "../src/chart/layout.js";
import { describeDelta, normalize } from "../src/chart/model.js";
import { axisFormat, decimalsOf, formatCompact, formatExact, formatLabel, group, linear, niceStep, niceTicks, unitParts } from "../src/chart/scale.js";
import { isSection, parseChartBlock, slideFromHash, splitColumns, splitNotes, splitSlides } from "../src/doc/blocks.js";
import { cells, dedent, parse, parseInline, plainText, safeUrl, slug } from "../src/doc/markdown.js";

// Every letter is 6 wide: enough to test fitting without a font.
const measure = (text) => text.length * 6;
const blocks = (md) => parse(md).children;
const inline = (md) => parseInline(md);
/** Every node of a tree, flat. */
function nodes(tree) {
  const out = [];
  const walk = (n) => {
    if (Array.isArray(n)) return n.forEach(walk);
    if (!n || typeof n !== "object") return;
    out.push(n);
    for (const key of ["children", "items", "head", "rows"]) if (n[key]) walk(n[key]);
  };
  walk(tree);
  return out;
}

// ---- ticks and numbers ---------------------------------------------------------------------

test("niceStep picks 1, 2 or 5 times a power of ten", () => {
  assert.equal(niceStep(100, 5), 20);
  assert.equal(niceStep(7, 5), 2);
  assert.equal(niceStep(0.9, 5), 0.2);
  assert.equal(niceStep(2400, 4), 1000);
  assert.equal(niceStep(0, 5), 1);
});

test("niceTicks covers the data with round numbers", () => {
  assert.deepEqual(niceTicks(0, 2745, 6).ticks, [0, 500, 1000, 1500, 2000, 2500, 3000]);
  assert.deepEqual(niceTicks(-15, 12, 4).ticks, [-20, -10, 0, 10, 20]);
  const small = niceTicks(0, 0.72, 4);
  assert.deepEqual(small.ticks, [0, 0.2, 0.4, 0.6, 0.8]);
  assert.equal(small.max, 0.8);
});

test("niceTicks gives an axis to one point, to zeros and to nonsense", () => {
  assert.deepEqual(niceTicks(0, 0).ticks, [0, 0.2, 0.4, 0.6, 0.8, 1]);
  const one = niceTicks(42, 42, 3);
  assert.equal(one.min, 0);
  assert.ok(one.max >= 42);
  const below = niceTicks(-7, -7, 3);
  assert.equal(below.max, 0);
  assert.ok(below.min <= -7);
  assert.deepEqual(niceTicks(NaN, Infinity).ticks.at(0), 0);
  assert.deepEqual(niceTicks(10, 2, 4), niceTicks(2, 10, 4));
});

test("decimalsOf counts what a step needs", () => {
  assert.equal(decimalsOf(5), 0);
  assert.equal(decimalsOf(0.25), 2);
  assert.equal(decimalsOf(0.1 + 0.2), 1);
  assert.equal(decimalsOf(1e-7), 7);
});

test("a unit leads, follows closely, or follows after a space", () => {
  assert.deepEqual(unitParts("$"), { prefix: "$", suffix: "" });
  assert.deepEqual(unitParts("%"), { prefix: "", suffix: "%" });
  assert.deepEqual(unitParts("ms"), { prefix: "", suffix: " ms" });
  assert.deepEqual(unitParts(null), { prefix: "", suffix: "" });
  assert.deepEqual(unitParts({ prefix: "~", suffix: "/s" }), { prefix: "~", suffix: "/s" });
});

test("numbers get thousands separators and a real minus", () => {
  assert.equal(group(1234567.5, 2), "1,234,567.50");
  assert.equal(formatExact(1234567), "1,234,567");
  assert.equal(formatExact(1234.5, "$"), "$1,234.5");
  assert.equal(formatExact(-1234.567, "$"), "−$1,234.57");
  assert.equal(formatExact(42, "ms"), "42 ms");
  assert.equal(formatExact(12.5, "%"), "12.5%");
  assert.equal(formatExact(0.5, null, 2), "0.50");
  assert.equal(formatExact(-0.001), "0");
  assert.equal(formatExact(null), "–");
  assert.equal(formatExact(NaN), "–");
});

test("big numbers go compact", () => {
  assert.equal(formatCompact(999), "999");
  assert.equal(formatCompact(1234), "1.23K");
  assert.equal(formatCompact(12500), "12.5K");
  assert.equal(formatCompact(312400, "$"), "$312K");
  assert.equal(formatCompact(1000000), "1M");
  assert.equal(formatCompact(999950), "1M");
  assert.equal(formatCompact(-4250000, "$"), "−$4.25M");
  assert.equal(formatCompact(2.5e9), "2.5B");
  assert.equal(formatLabel(9999), "9,999");
  assert.equal(formatLabel(10000), "10K");
  assert.equal(formatLabel(null), "");
});

test("an axis writes all its ticks one way", () => {
  const small = niceTicks(0, 2745, 6);
  assert.deepEqual(small.ticks.map(axisFormat(small)), ["0", "500", "1,000", "1,500", "2,000", "2,500", "3,000"]);
  const big = niceTicks(0, 312400, 4);
  assert.deepEqual(big.ticks.map(axisFormat(big, "$")), ["$0", "$100K", "$200K", "$300K", "$400K"]);
  const fine = niceTicks(0, 0.72, 4);
  assert.deepEqual(fine.ticks.map(axisFormat(fine)), ["0.0", "0.2", "0.4", "0.6", "0.8"]);
});

test("linear maps a domain to pixels, and a flat domain to its start", () => {
  const y = linear(0, 100, 300, 100);
  assert.equal(y(0), 300);
  assert.equal(y(50), 200);
  assert.equal(linear(5, 5, 10, 90)(5), 10);
});

// ---- layout ----------------------------------------------------------------------------------

test("truncate cuts with an ellipsis and never overflows", () => {
  assert.equal(truncate("Short", 100, measure), "Short");
  const cut = truncate("A category with a very long name", 60, measure);
  assert.ok(cut.endsWith("…"));
  assert.ok(measure(cut) <= 60);
  assert.equal(truncate("Anything", 3, measure), "");
});

test("wrapLines keeps to its lines and cuts the last", () => {
  assert.deepEqual(wrapLines("one two three", 200, measure), ["one two three"]);
  const lines = wrapLines("a title that goes on and on until it must wrap or be cut somewhere", 120, measure, 2);
  assert.equal(lines.length, 2);
  assert.ok(lines.every((l) => measure(l) <= 120));
  assert.ok(lines[1].endsWith("…"));
  assert.deepEqual(wrapLines("", 100, measure), []);
});

test("labels sit flat when they fit, turn when few, skip when many", () => {
  assert.equal(fitLabels(["Jan", "Feb", "Mar"], 80, measure).mode, "flat");
  const turned = fitLabels(["A long category name", "Another long one", "Short"], 40, measure);
  assert.equal(turned.mode, "rotate");
  assert.ok(turned.height > 22);
  const many = Array.from({ length: 60 }, (_, i) => `Day ${i + 1}`);
  const skipped = fitLabels(many, 12, measure);
  assert.equal(skipped.mode, "skip");
  assert.ok(skipped.step * 12 >= measure("Day 60"), "shown labels do not touch");
  // A line's labels skip rather than turn while at least every third stays.
  assert.equal(fitLabels(many.slice(0, 12), 30, measure, { prefer: "skip" }).mode, "skip");
  assert.deepEqual(fitLabels([], 10, measure), { mode: "flat", step: 1, texts: [], height: 0, angle: 0 });
  // A label longer than any sane width is cut, whatever the mode.
  const long = fitLabels(["x".repeat(400), "y"], 30, measure);
  assert.ok(measure(long.texts[0]) <= 112);
});

test("stack puts positives up and negatives down", () => {
  const s = stack([[10, -5, null], [20, -10, 4], [5, 5, 0]], 3);
  assert.deepEqual(s[0], [[0, 10], [0, -5], [0, 0]]);
  assert.deepEqual(s[1], [[10, 30], [-5, -15], [0, 4]]);
  assert.deepEqual(s[2], [[30, 35], [0, 5], [4, 4]]);
});

test("extent ignores gaps and says when there is nothing", () => {
  assert.deepEqual(extent([3, null, -2, undefined, NaN, 9]), [-2, 9]);
  assert.equal(extent([null, undefined]), null);
  assert.equal(extent([]), null);
});

test("paths are well formed for any size", () => {
  assert.match(barPath(0, 0, 20, 100, 4, "up"), /^M0,100V4Q0,0 4,0H16Q20,0 20,4V100Z$/);
  // Too small to round: a plain box, not a broken curve.
  assert.equal(barPath(0, 0, 20, 0.5, 4, "up"), "M0,0H20V0.5H0Z");
  for (const end of ["up", "down", "left", "right"]) assert.ok(!barPath(1, 2, 3, 4, 4, end).includes("NaN"));
  assert.equal(linePath([[0, 0], [10, 5], null, [30, 5]]), "M0,0L10,5M30,5");
  assert.equal(linePath([]), "");
  const area = areaPath([[0, 0], [10, 5], null, [30, 5]], [[0, 20], [10, 20], [20, 20], [30, 20]]);
  assert.equal(area.split("Z").length - 1, 2, "a gap splits the fill in two");
  assert.ok(!arcPath(50, 50, 20, 40, 0, Math.PI * 2).includes("NaN"));
  assert.ok(arcPath(50, 50, 0, 40, 0, 1).startsWith("M50,50"));
});

test("pie slices share the circle and skip what cannot be shown", () => {
  const slices = pieSlices([1, 1, 2]);
  assert.equal(slices.length, 3);
  assert.equal(slices[2].share, 0.5);
  assert.ok(Math.abs(slices[2].a1 - Math.PI * 2) < 1e-9);
  assert.deepEqual(pieSlices([0, 0]), []);
  assert.equal(pieSlices([5, -3, NaN])[1].share, 0);
});

test("a pie of many parts folds the small ones into Other", () => {
  const few = foldSlices(["A", "B"], [1, 2]);
  assert.deepEqual(few, { labels: ["A", "B"], values: [1, 2], folded: 0 });
  const many = foldSlices(["A", "B", "C", "D", "E", "F", "G", "H"], [5, 30, 1, 20, 2, 10, 8, 3]);
  assert.deepEqual(many.labels, ["A", "B", "D", "F", "G", "Other"]);
  assert.deepEqual(many.values, [5, 30, 20, 10, 8, 6]);
  assert.equal(many.folded, 3);
});

test("flow wraps items into rows", () => {
  const { at, rows } = flow([50, 50, 50], 120, 10);
  assert.deepEqual(at, [[0, 0], [60, 0], [0, 1]]);
  assert.equal(rows, 2);
  assert.equal(flow([], 100, 10).rows, 0);
  // One item wider than the row still gets a row.
  assert.deepEqual(flow([500], 100, 10).at, [[0, 0]]);
});

test("bandAt finds the category under a pointer and stays in range", () => {
  assert.equal(bandAt(55, 10, 20, 5), 2);
  assert.equal(bandAt(-100, 10, 20, 5), 0);
  assert.equal(bandAt(1000, 10, 20, 5), 4);
  assert.equal(bandAt(50, 10, 20, 0), -1);
});

// ---- the chart spec ------------------------------------------------------------------------

test("normalize makes a spec regular", () => {
  const m = normalize({ labels: ["A", "B", "C"], series: [{ name: "X", data: [1, "2,000", null] }, { data: [4] }] });
  assert.equal(m.type, "bar");
  assert.deepEqual(m.series[0].data, [1, 2000, null]);
  assert.deepEqual(m.series[1].data, [4, null, null]);
  assert.equal(m.series[1].name, "Series 2");
  assert.equal(m.highlight, -1);
  assert.equal(m.zoom, 1);
});

test("normalize takes the short forms", () => {
  assert.deepEqual(normalize({ data: [1, 2] }).labels, ["1", "2"]);
  assert.equal(normalize({ series: [3, 4, 5] }).series[0].name, "Value");
  const donut = normalize({ type: "donut", labels: ["A"], series: [{ data: [1] }] });
  assert.equal(donut.type, "pie");
  assert.equal(donut.donut, true);
  assert.equal(normalize({ type: "column" }).type, "bar");
  assert.equal(normalize({ highlight: "B", labels: ["A", "B"], data: [1, 2] }).highlight, 1);
  // Empty is a chart with nothing in it, not an error.
  const empty = normalize({});
  assert.deepEqual([empty.labels, empty.series], [[], []]);
  assert.equal(normalize({ data: [Infinity] }).series[0].data[0], null);
});

test("normalize says what is wrong in words", () => {
  assert.throws(() => normalize({ type: "radar" }), /no chart type "radar": bar, line, area, pie/);
  assert.throws(() => normalize({ serise: [] }), /chart\(\) has no "serise"/);
  assert.throws(() => normalize({ series: [{ name: "X", data: [1, "many"] }] }), /series "X" has a value that is not a number: "many"/);
  assert.throws(() => normalize({ series: [{ name: "X" }] }), /series 1 needs data/);
  assert.throws(() => normalize({ type: "pie", series: [{ data: [1, -2] }] }), /negative/);
  assert.throws(() => normalize({ type: "pie", series: [{ data: [1] }, { data: [2] }] }), /one series/);
  assert.throws(() => normalize({ highlight: "Z", labels: ["A"], data: [1] }), /highlight/);
  assert.throws(() => normalize("bar"), /spec is an object/);
});

test("the accent goes to the first series, or to the emphasized one", () => {
  const plain = seriesColors([{}, {}, {}]);
  assert.deepEqual(plain.map((c) => c.color), ["var(--ak-s1)", "var(--ak-s2)", "var(--ak-s3)"]);
  const marked = seriesColors([{}, { emphasis: true }, {}]);
  assert.equal(marked[1].color, "var(--ak-s1)");
  assert.ok(marked[0].color.startsWith("var(--ak-n") && marked[2].color.startsWith("var(--ak-n"));
  assert.notEqual(marked[0].color, marked[2].color);
  assert.equal(seriesColors([{ color: "#ff0000" }])[0].color, "#ff0000");
  // No hue is used twice: past the last slot a series is gray.
  const many = seriesColors(Array.from({ length: 8 }, () => ({})));
  assert.equal(new Set(many.slice(0, SLOT_COUNT).map((c) => c.color)).size, SLOT_COUNT);
  assert.equal(many[7].color, "var(--ak-n1)");
});

test("each look has its own chart colors, led by its accent", () => {
  const night = chartVariables("arakun");
  const paper = chartVariables("paper");
  assert.equal(night["--ak-s1"], "#ffb547");
  assert.equal(paper["--ak-s1"], "#1daf9c");
  for (const vars of [night, paper]) {
    const slots = Array.from({ length: SLOT_COUNT }, (_, i) => vars[`--ak-s${i + 1}`]);
    assert.ok(slots.every((c) => /^#[0-9a-f]{6}$/.test(c)));
    assert.equal(new Set(slots).size, SLOT_COUNT);
  }
  assert.deepEqual(Object.keys(night), Object.keys(paper));
  for (const name of Object.keys(LOOKS)) {
    const vars = chartVariables(name);
    assert.equal(vars["--ak-s1"], LOOKS[name].accent);
    assert.deepEqual(Object.keys(vars), Object.keys(night));
  }
});

test("a delta has a direction, a sign and a word", () => {
  assert.deepEqual(describeDelta(8.4), { dir: "up", tone: "good", text: "+8.4%", word: "Up", note: "" });
  const down = describeDelta({ value: -12, label: "vs August", good: "down" });
  assert.deepEqual([down.dir, down.tone, down.text, down.word, down.note], ["down", "good", "−12%", "Down", "vs August"]);
  assert.equal(describeDelta({ value: 3, good: "down" }).tone, "bad");
  assert.deepEqual([describeDelta(0).dir, describeDelta(0).word, describeDelta(0).text], ["flat", "No change", "0%"]);
  assert.equal(describeDelta({ value: "+0.4 pts" }).dir, "up");
  assert.equal(describeDelta({ value: 120, unit: "ms" }).text, "+120 ms");
  assert.throws(() => describeDelta({ value: NaN }), /delta/);
});

// ---- Markdown: blocks ----------------------------------------------------------------------

test("headings, paragraphs and rules", () => {
  const b = blocks("# Title\n\nSome *text*\nover two lines.\n\n---\n\n###### Small #####\n#NotAHeading");
  assert.deepEqual(b.map((n) => n.type), ["heading", "paragraph", "rule", "heading", "paragraph"]);
  assert.equal(b[0].level, 1);
  assert.equal(b[0].id, "title");
  assert.equal(b[3].level, 6);
  assert.equal(plainText(b[3].children), "Small");
  assert.equal(plainText(b[4].children), "#NotAHeading");
  assert.equal(plainText(b[1].children), "Some text\nover two lines.");
});

test("heading anchors are unique and never empty", () => {
  const b = blocks("# Setup\n## Setup\n## !!!\n## Über uns");
  assert.deepEqual(b.map((n) => n.id), ["setup", "setup-2", "section", "uber-uns"]);
  assert.equal(slug("  Hello, World!  "), "hello-world");
});

test("lists: bullets, numbers, nesting and tasks", () => {
  const [list] = blocks("- one\n- two\n  - inner a\n  - inner b\n- three");
  assert.equal(list.type, "list");
  assert.equal(list.ordered, false);
  assert.equal(list.tight, true);
  assert.equal(list.items.length, 3);
  assert.equal(list.items[1].children[1].type, "list");
  assert.equal(list.items[1].children[1].items.length, 2);

  const [numbered] = blocks("3. three\n4. four");
  assert.deepEqual([numbered.ordered, numbered.start, numbered.items.length], [true, 3, 2]);

  const [tasks] = blocks("- [x] done\n- [ ] open\n- plain");
  assert.deepEqual(tasks.items.map((i) => i.task), [true, false, null]);
  assert.equal(plainText(tasks.items[0].children[0].children), "done");

  const [loose] = blocks("- one\n\n- two");
  assert.equal(loose.tight, false);
  // A list of another kind ends the first.
  assert.deepEqual(blocks("- a\n1. b").map((n) => n.ordered), [false, true]);
  // A year at the start of a line is prose, not a list that starts at 2026.
  assert.deepEqual(blocks("It began in\n2026. A good year.").map((n) => n.type), ["paragraph"]);
});

test("a list item holds paragraphs and code", () => {
  const [list] = blocks("1. First\n\n   More of the first.\n\n   ```\n   code\n   ```\n2. Second");
  assert.equal(list.items.length, 2);
  assert.deepEqual(list.items[0].children.map((n) => n.type), ["paragraph", "paragraph", "code"]);
  assert.equal(list.items[0].children[2].text, "code");
});

test("blockquotes nest and take lazy lines", () => {
  const [quote] = blocks("> A quote\nthat runs on.\n>\n> > Inner");
  assert.equal(quote.type, "quote");
  assert.deepEqual(quote.children.map((n) => n.type), ["paragraph", "quote"]);
  assert.equal(plainText(quote.children[0].children), "A quote\nthat runs on.");
});

test("code blocks keep their text exactly", () => {
  const [code] = blocks("```js\nconst a = '<b>' && `x`;\n  indented\n```");
  assert.deepEqual([code.type, code.lang, code.text], ["code", "js", "const a = '<b>' && `x`;\n  indented"]);
  const [tilde] = blocks("~~~\n```\nstill code\n~~~");
  assert.equal(tilde.text, "```\nstill code");
  // A fence that never closes runs to the end, and loses nothing.
  assert.equal(blocks("```\nopen")[0].text, "open");
  assert.equal(blocks("    indented code\n    more")[0].text, "indented code\nmore");
  // Nothing inside is Markdown.
  assert.equal(blocks("```\n# not a heading\n*not em*\n```")[0].text, "# not a heading\n*not em*");
});

test("tables: alignment, inline cells, ragged rows", () => {
  const [table] = blocks("| Phase | Before | After |\n|:--|--:|:-:|\n| **Load** | 380 | 350 |\n| Short |\n| a | b | c | extra |");
  assert.equal(table.type, "table");
  assert.deepEqual(table.align, ["left", "right", "center"]);
  assert.equal(table.head.length, 3);
  assert.equal(table.rows[0][0][0].type, "strong");
  assert.deepEqual(table.rows[1].map(plainText), ["Short", "", ""]);
  assert.equal(table.rows[2].length, 3);
  assert.deepEqual(cells("| a \\| b | c |"), ["a | b", "c"]);
  // A line with a bar and no rule under it is a paragraph.
  assert.equal(blocks("a | b\nc | d")[0].type, "paragraph");
});

// ---- Markdown: inline ----------------------------------------------------------------------

test("emphasis, strong, strikethrough and code", () => {
  assert.deepEqual(inline("a *b* **c** ~~d~~ `e`").map((n) => n.type), ["text", "em", "text", "strong", "text", "del", "text", "code"]);
  assert.deepEqual(inline("_em_ and __strong__").map((n) => n.type), ["em", "text", "strong"]);
  assert.equal(inline("`` a ` b ``")[0].value, "a ` b");
});

test("nested and awkward emphasis", () => {
  const both = inline("***both***");
  assert.equal(both.length, 1);
  assert.equal(both[0].type, "em");
  assert.equal(both[0].children[0].type, "strong");
  assert.equal(plainText(both), "both");

  const nested = inline("**bold with *em* inside**");
  assert.equal(nested[0].type, "strong");
  assert.deepEqual(nested[0].children.map((n) => n.type), ["text", "em", "text"]);

  // Underscores inside a word are letters.
  assert.deepEqual(inline("snake_case_name and 2*3*4"), [{ type: "text", value: "snake_case_name and 2" }, { type: "em", children: [{ type: "text", value: "3" }] }, { type: "text", value: "4" }]);
  // Marks with nothing to pair with stay as they are.
  assert.equal(plainText(inline("a * b ** c")), "a * b ** c");
  assert.deepEqual(inline("*open"), [{ type: "text", value: "*open" }]);
  assert.deepEqual(inline("**a*"), [{ type: "text", value: "*" }, { type: "em", children: [{ type: "text", value: "a" }] }]);
  assert.equal(plainText(inline("~one tilde~")), "~one tilde~");
  // Unbalanced nesting never loses text.
  for (const src of ["*a **b* c**", "**a *b** c*", "_*__*_", "***", "* * *", "**__**__", "*a _b* c_"]) {
    const marks = (s) => s.replace(/[*_]/g, "");
    assert.equal(marks(plainText(inline(src))), marks(src), src);
  }
});

test("escapes and entities become plain characters", () => {
  assert.deepEqual(inline("\\*not em\\* \\# \\\\"), [{ type: "text", value: "*not em* # \\" }]);
  assert.deepEqual(inline("&amp; &lt;b&gt; &copy; &#65; &#x42; &nosuch; &"), [{ type: "text", value: "& <b> © A B &nosuch; &" }]);
  assert.equal(inline("&#0; &#xD800; &#99999999;")[0].value, "� � &#99999999;");
  // Inside code nothing is decoded.
  assert.equal(inline("`&amp; \\*`")[0].value, "&amp; \\*");
});

test("line breaks: two spaces or a backslash", () => {
  assert.deepEqual(inline("a  \nb").map((n) => n.type), ["text", "br", "text"]);
  assert.deepEqual(inline("a\\\nb").map((n) => n.type), ["text", "br", "text"]);
  assert.deepEqual(inline("a\nb"), [{ type: "text", value: "a\nb" }]);
});

test("links and images", () => {
  const [link] = inline('[the *docs*](https://example.com/a_(b) "Title")');
  assert.deepEqual([link.type, link.href, link.title], ["link", "https://example.com/a_(b)", "Title"]);
  assert.equal(link.children[1].type, "em");
  const [image] = inline("![A *chart*](img/chart.png 'Cap')");
  assert.deepEqual(image, { type: "image", src: "img/chart.png", alt: "A chart", title: "Cap" });
  assert.equal(inline("[mail](mailto:a@b.co)")[0].href, "mailto:a@b.co");
  assert.equal(inline("[top](#summary)")[0].href, "#summary");
  assert.equal(inline("<https://example.com/x?y=1>")[0].href, "https://example.com/x?y=1");
  assert.equal(inline("<me@example.com>")[0].href, "mailto:me@example.com");
  assert.equal(inline("[spaced](<my file.html>)")[0].href, "my file.html");
  // Brackets that are not links are text.
  assert.equal(plainText(inline("[not a link] and [x] (y) ![z]")), "[not a link] and [x] (y) ![z]");
  // A link holds no link.
  const outer = inline("[a [b](https://b.example) c](https://a.example)");
  assert.equal(outer.filter((n) => n.type === "link").length, 1);
  assert.equal(outer.find((n) => n.type === "link").href, "https://b.example");
});

// ---- Markdown: what may not pass -----------------------------------------------------------

test("safeUrl lets through http, https, mailto and relative addresses only", () => {
  for (const ok of ["https://example.com", "HTTP://EXAMPLE.COM/a", "mailto:a@b.co", "page.html", "./a/b.png", "../x", "/root", "#anchor", "?q=1", "//cdn.example/x.png", "a:b/c".replace("a:b", "sub/a:b")]) {
    assert.equal(safeUrl(ok), ok, ok);
  }
  for (const bad of [
    "javascript:alert(1)",
    "JaVaScRiPt:alert(1)",
    "  javascript:alert(1)",
    "java\tscript:alert(1)",
    "java\nscript:alert(1)",
    "\u0001javascript:alert(1)",
    "vbscript:msgbox(1)",
    "data:text/html,<script>alert(1)</script>",
    "data:image/png;base64,AAAA",
    "file:///etc/passwd",
    "blob:https://example.com/x",
    "chrome://settings",
    "x-custom:whatever",
    "",
    "   ",
    null,
    42,
  ]) {
    assert.equal(safeUrl(bad), null, String(bad));
  }
});

test("an image may also be a data: picture, and nothing else new", () => {
  assert.equal(safeUrl("data:image/png;base64,AAAA", { image: true }), "data:image/png;base64,AAAA");
  assert.equal(safeUrl("data:image/svg+xml,%3Csvg/%3E", { image: true }), "data:image/svg+xml,%3Csvg/%3E");
  assert.equal(safeUrl("data:text/html;base64,AAAA", { image: true }), null);
  assert.equal(safeUrl("data:image/png.html,x", { image: true }), null);
  assert.equal(safeUrl("javascript:alert(1)", { image: true }), null);
  assert.equal(safeUrl("mailto:a@b.co", { image: true }), null);
});

test("a link to a script keeps its words and loses its address", () => {
  for (const src of [
    "[x](javascript:alert(1))",
    "[x](JAVASCRIPT:alert(1))",
    "[x](java&#115;cript:alert(1))",
    "[x](&#106;avascript:alert(1))",
    "[x](javascript&colon;alert(1))",
    "[x](<javascript:alert(1)>)",
    "[x](\\javascript:alert(1))",
    "[x](data:text/html;base64,PHNjcmlwdD5hbGVydCgxKTwvc2NyaXB0Pg==)",
    "[x](vbscript:msgbox(1))",
    "<javascript:alert(1)>",
    "![x](javascript:alert(1))",
    "![x](data:text/html,hi)",
  ]) {
    const all = nodes(inline(src));
    assert.ok(!all.some((n) => n.type === "link" || n.type === "image"), src);
    assert.ok(plainText(inline(src)).includes("x") || src.startsWith("<"), src);
  }
  // Whatever gets through as a link or image passes safeUrl.
  const mixed = "[a](https://ok.example) [b](javascript:1) ![c](c.png) ![d](javascript:1) <https://e.example> [f](  javascript:alert(1)  )";
  for (const n of nodes(inline(mixed))) {
    if (n.type === "link") assert.equal(safeUrl(n.href), n.href);
    if (n.type === "image") assert.equal(safeUrl(n.src, { image: true }), n.src);
  }
});

test("HTML in the Markdown is text, never markup", () => {
  const vectors = [
    "<script>alert(1)</script>",
    "<img src=x onerror=alert(1)>",
    "<svg onload=alert(1)>",
    '<a href="javascript:alert(1)">x</a>',
    "<iframe src=//evil.example></iframe>",
    "<!-- comment --><style>*{display:none}</style>",
    "text <b onmouseover=alert(1)>bold</b> text",
    "&lt;script&gt;alert(1)&lt;/script&gt;",
    "<div>\n\n<script>alert(1)</script>\n\n</div>",
    "- <script>alert(1)</script>\n- > <img onerror=alert(1) src=x>",
    "| <script>a</script> | b |\n|--|--|\n| <img onerror=x> | c |",
    "# <script>alert(1)</script>",
    "[<img src=x onerror=alert(1)>](https://example.com)",
    '![alt"onerror="alert(1)](x.png)',
    '[x](https://example.com "t\\"onmouseover=\\"alert(1)")',
  ];
  // The tree has only these kinds of node; none of them is HTML.
  const kinds = new Set(["heading", "paragraph", "list", "quote", "code", "table", "rule", "text", "em", "strong", "del", "link", "image", "br"]);
  for (const src of vectors) {
    const tree = parse(src);
    for (const n of nodes(tree.children)) {
      if (n.type) assert.ok(kinds.has(n.type), `${src}: ${n.type}`);
      // Only these keys carry strings, and the renderer sets each as text or as a checked address.
      for (const key of Object.keys(n)) assert.ok(["type", "level", "children", "id", "ordered", "start", "tight", "items", "task", "lang", "text", "align", "head", "rows", "value", "href", "src", "alt", "title"].includes(key), `${src}: ${key}`);
    }
  }
  // The markup survives as the letters it was written with.
  const [p] = blocks("<script>alert(1)</script>");
  assert.deepEqual(p.children, [{ type: "text", value: "<script>alert(1)</script>" }]);
  assert.equal(plainText(blocks("&lt;script&gt;alert(1)&lt;/script&gt;")[0].children), "<script>alert(1)</script>");
  assert.equal(plainText(blocks("<img src=x onerror=alert(1)>")[0].children), "<img src=x onerror=alert(1)>");
  // Quotes in an alt or a title stay inside the string.
  const [img] = inline('![alt"onerror="alert(1)](x.png)');
  assert.deepEqual([img.type, img.alt, img.src], ["image", 'alt"onerror="alert(1)', "x.png"]);
  // An id made from a heading is letters, digits and hyphens.
  assert.match(blocks('# <img src=x onerror=alert(1)> "quoted" id')[0].id, /^[\p{L}\p{N}-]+$/u);
});

test("the parser does not hang or throw on junk", () => {
  const junk = ["[".repeat(2000), "*".repeat(2001), "`".repeat(999), "[a](".repeat(500), "> ".repeat(300) + "x", "- ".repeat(200) + "x", "|".repeat(500) + "\n" + "|-".repeat(250), "\u0000￾\ud800", "![".repeat(800) + "](x)".repeat(800)];
  for (const src of junk) {
    const started = Date.now();
    assert.doesNotThrow(() => parse(src));
    assert.ok(Date.now() - started < 2000, `slow on ${src.slice(0, 12)}…`);
  }
  assert.deepEqual(parse("").children, []);
  assert.deepEqual(parse(null).children, []);
});

test("dedent takes the common indent off Markdown written inside HTML", () => {
  assert.equal(dedent("\n    # Title\n\n    - a\n      - b\n\n  "), "# Title\n\n- a\n  - b");
  assert.equal(dedent("flat\n  kept"), "flat\n  kept");
  assert.equal(dedent(""), "");
});

// ---- chart blocks and slides ---------------------------------------------------------------

test("a chart block is JSON or lines of label: value", () => {
  assert.deepEqual(parseChartBlock('{ "type": "line", "labels": ["a"], "series": [{ "data": [1] }] }'), { type: "line", labels: ["a"], series: [{ data: [1] }] });
  assert.deepEqual(parseChartBlock("Apples: 12\nPears: 7.5\n\nPlums: -3"), { type: "bar", labels: ["Apples", "Pears", "Plums"], series: [{ data: [12, 7.5, -3] }] });
  const rich = parseChartBlock("title: Q3: growth\ntype: line\nunit: $\nstacked: yes\n10:00: 1,200\nRevenue: $4,500\nShare: 40%");
  assert.equal(rich.title, "Q3: growth");
  assert.equal(rich.type, "line");
  assert.equal(rich.unit, "$");
  assert.equal(rich.stacked, true);
  assert.deepEqual(rich.labels, ["10:00", "Revenue", "Share"]);
  assert.deepEqual(rich.series[0].data, [1200, 4500, 40]);
});

test("a chart block that makes no sense says where", () => {
  assert.throws(() => parseChartBlock('{ "type": "bar", '), /not valid JSON/);
  assert.throws(() => parseChartBlock("[1, 2]"), /label: number/);
  assert.throws(() => parseChartBlock("{}x"), /not valid JSON/);
  assert.throws(() => parseChartBlock("Apples: 12\nPears: many"), /line 2: expected "label: number", got "Pears: many"/);
  assert.throws(() => parseChartBlock("no colon here"), /line 1/);
  assert.throws(() => parseChartBlock("title: Only a title"), /no values/);
  assert.throws(() => parseChartBlock("   "), /empty/);
});

test("slides split on lines that are exactly three dashes", () => {
  assert.deepEqual(splitSlides("# One\n\n---\n\n## Two\ntext\n---\nThree"), ["# One", "## Two\ntext", "Three"]);
  // Not exactly ---: a rule inside the slide.
  assert.deepEqual(splitSlides("a\n----\nb\n --- \nc\n- - -\nd"), ["a\n----\nb\n --- \nc\n- - -\nd"]);
  // Inside a fence it is the block's text.
  assert.deepEqual(splitSlides("```yaml\na: 1\n---\nb: 2\n```\n---\nnext"), ["```yaml\na: 1\n---\nb: 2\n```", "next"]);
  assert.deepEqual(splitSlides("~~~\n```\n---\n~~~\n---\nnext").length, 2);
  // Empty slides go, and so do the line ends of another system.
  assert.deepEqual(splitSlides("---\n\n---\none\r\n---\r\ntwo\n---\n"), ["one", "two"]);
  assert.deepEqual(splitSlides(""), []);
});

test("the slide in the address is clamped to the deck", () => {
  assert.equal(slideFromHash("#3", 12), 2);
  assert.equal(slideFromHash("", 12), 0);
  assert.equal(slideFromHash("#0", 12), 0);
  assert.equal(slideFromHash("#99", 12), 11);
  assert.equal(slideFromHash("#summary", 12), 0);
  assert.equal(slideFromHash("#3", 0), 0);
});

test("a line that starts with Note: starts the speaker notes", () => {
  assert.deepEqual(splitNotes("## Plan\n\n- one\n\nNote: say why.\nThen the rest."), { body: "## Plan\n\n- one", notes: "say why.\nThen the rest." });
  assert.deepEqual(splitNotes("note:\n\n- a\n- b"), { body: "", notes: "- a\n- b" });
  assert.deepEqual(splitNotes("## No notes"), { body: "## No notes", notes: "" });
  // Not at the start of a line, or inside a fence: text of the slide.
  assert.deepEqual(splitNotes("A Note: here\n```\nNote: code\n```"), { body: "A Note: here\n```\nNote: code\n```", notes: "" });
  assert.deepEqual(splitNotes("Notes: plural is a paragraph"), { body: "Notes: plural is a paragraph", notes: "" });
});

test("a line of ||| splits a slide into columns under its heading", () => {
  assert.deepEqual(splitColumns("## Before and after\n\nold\n|||\nnew"), { head: "## Before and after", columns: ["old", "new"] });
  assert.deepEqual(splitColumns("left\n\n|||\n\nmiddle\n|||\nright"), { head: "", columns: ["left", "middle", "right"] });
  // One column is no columns.
  assert.deepEqual(splitColumns("## Plain\ntext"), { head: "", columns: ["## Plain\ntext"] });
  // A heading further down stays in its column; a fence keeps its |||.
  assert.deepEqual(splitColumns("a\n## b\n|||\nc"), { head: "", columns: ["a\n## b", "c"] });
  assert.deepEqual(splitColumns("```\n|||\n```\nx"), { head: "", columns: ["```\n|||\n```\nx"] });
  // Empty columns go.
  assert.deepEqual(splitColumns("|||\na\n|||\n|||\nb"), { head: "", columns: ["a", "b"] });
});

test("a slide of only a ## heading, and maybe one line, is a section", () => {
  assert.equal(isSection("## Part two"), true);
  assert.equal(isSection("## Part two\n\nWhere the money goes"), true);
  assert.equal(isSection("# Title"), false);
  assert.equal(isSection("## Part two\n\nOne line\nand another"), false);
  assert.equal(isSection("## Part two\n\n- a list"), false);
  assert.equal(isSection("## Part two\n\none\n\ntwo"), false);
  assert.equal(isSection(""), false);
});
