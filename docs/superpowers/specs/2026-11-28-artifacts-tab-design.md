# The Artifacts tab

Date: 2026-11-28. Issues: ARAKUN-64 (3D scenes), ARAKUN-63 (diagrams) and their
sub-issues in the Linear project "Isometric tab".

## Goal

The Isometric tab plays scenes that a Rust engine draws from Rhai scripts. It
becomes the **Artifacts** tab: a place where an agent makes something to look at
and you keep, show and share it. An artifact is one HTML page. Scenes are one
kind of artifact, next to diagrams, charts, documents, slides and any other page.

Why HTML: sharing. A page saved as one self-contained file is what a later
artifact share server hosts. Nothing in the tab may depend on Arakun being there
when the page is opened somewhere else.

## Decisions

1. **An artifact is an HTML file** in `artifacts/` at the environment's root:
   `artifacts/<name>.html`. Its name is its `<title>`, its one-line description
   is `<meta name="description">`. Files next to it (images, JSON) are served
   too, so a page can use relative URLs.
2. **The page is the artifact, controls and all.** Play and pause, the timeline,
   the Guide steps, the look switch and the camera are drawn by the page, not by
   the tab. A shared artifact then works the same in any browser. The tab only
   lists, creates, changes, reloads and exports.
3. **The kit.** Pages may load `/_kit/kit.js`, one classic script that sets
   `globalThis.arakun`. It bundles three.js and gives scenes, diagrams, charts,
   documents and slides in Arakun's looks. A page that does not load the kit is
   still a valid artifact. The kit is built from `artifacts-kit/` with esbuild;
   its `dist/` is committed and embedded, like `phone/dist`, so `cargo build`
   needs no Node.
4. **Loopback servers** in the app serve the pages. Each `artifacts/` folder
   gets a port of its own (`http://127.0.0.1:<port>/<file>`), and so do the
   artifacts that ship with Arakun, so the browser keeps the pages of two
   projects apart: one cannot read the other's files or saved state. Every
   port also serves the kit at `/_kit/kit.js`. `file://` would block modules,
   `fetch` and relative data. A server answers only `GET` and `HEAD`, only for
   a `Host` of `127.0.0.1:<port>` (so a rebound DNS name is refused), only
   files inside its folder, and sends no CORS headers.
5. **The tab shows the page in Arakun's browser** (CEF) through a bare page
   host: `BrowserView` without its toolbar. In a build without the browser the
   tab still lists, creates and exports, and "Open in browser" shows the page in
   the system's browser.
6. **Export.** HTML: the same file with the kit written in place of its
   `<script src="/_kit/kit.js">`, and the scripts, style sheets and `src`
   pictures of its folder written in too. The modules its scripts import from
   the folder go into an import map as `data:` URLs, under bare names the
   rewritten specifiers point at; this is the file the share server
   will take. PNG: a capture of the page. The
   kit adds, for scenes, WebM, SVG and animated SVG (line look only), which the
   page offers itself.
7. **New and Change** stay an ordinary agent session, as in the Isometric tab:
   the tab writes the prompt, the agent writes the file, the tab reloads when the
   file changes.
8. **Rhai scenes go.** The twelve scenes in `iso/` are ported to kit scenes in
   `artifacts/`, the engine in `src/iso` and `arakun iso` are removed, and a
   saved sidebar layout that says `isometric` opens Artifacts. Widgets keep
   Rhai; that is `core`, not this.
9. **Names.** Tab and view: Artifacts. Folder: `artifacts/`. Command:
   `arakun artifact`. Skill: `arakun-artifacts`. Code: `src/artifacts/`,
   `src/artifacts_view.rs`. The issue label `area: iso` is renamed by a person.

## The kit (`globalThis.arakun`)

One script, no imports, works from any origin and when inlined.

### Shared

- **Looks.** `arakun` (night blue ground, light ink, amber accent) and `paper`
  (white, near-black ink, teal accent), as CSS variables on `:root`:
  `--ink`, `--ground`, `--accent`, `--mute`. The page starts in the look the URL
  asks for (`?look=paper`), then the saved one, then `arakun`. Fonts: Geist and
  Geist Mono, embedded in the kit as `@font-face` data.
- **Chrome.** A slim bar the kit draws over the page's bottom edge: what the
  artifact kind needs (play, timeline, steps, look, camera reset, export). It
  hides with `?chrome=0` and while a capture runs.
- **Host hooks.** `arakun.ready` (a promise: fonts loaded, first frame drawn),
  `arakun.capture({ width, t })` (resolves to a PNG data URL), and
  `arakun.errors` (messages of what failed). The tab and `arakun artifact check`
  call these through the browser; nothing calls back into Arakun.

### Scenes: `arakun.scene(options, frame)`

Real 3D with three.js: a depth buffer, and a camera you orbit, zoom and pan
(pointer and wheel; it starts at the isometric view, orthographic). The vocabulary
is the Rhai one, so the old scenes port line by line: `slab`, `cylinder`,
`tube`, `plate`, `disc`, `line`, `text`, `label`, `card`, `ellipsoid`, `sphere`,
`decal`, `shadow`, the chained looks (`accent`, `dark`, `mid`, `color`, `fill`,
`ink`, `dashed`, `flow`, `alpha`, `clip`), and the motion helpers (`keyed`,
`progress`, `ease`, `lerp`, `clamp`, `along`, `centered`). `frame({ t, tau })`
returns the shapes for that moment; the kit reuses meshes between frames.
`options`: `seconds`, `steps`, `hold`, `look`, `style`.

Two renderings, with a switch in the chrome: **line** (three flat tones picked
by the face's direction relative to the camera, ink outlines from the shapes'
edges) and **lit** (shaded, soft shadows). Guide mode works as before: `t`
stops at each step, `tau` keeps running.

### Diagrams: `arakun.diagram(source | graph, options)`

Nodes and labeled edges, laid out by the kit (layered, in any of Mermaid's
four directions). Input is Mermaid's `flowchart` subset (nodes, shapes, edge
labels, subgraphs), as text or as `"#id"` of the `<script type="text/plain">`
that holds it, or the same as data. The kit has its own reader and layout:
no Mermaid, no dagre. A line it cannot read is reported and skipped.

Two renderings, with a switch in the chrome: flat (SVG in the look's
variables, with zoom and pan) and isometric (the same layout handed to the
scene module: nodes become slabs). Edges can animate: `flow` runs dashes
along every arrow, and steps light one part at a time through the Guide. A
step is written in the text as `%% step N: ids` with `%% caption N: text`,
or given in `options.steps`. A diagram with steps starts in Guide, not in
Video: a drawing that changes by itself is hard to read.

Exports SVG (colors written out) and PNG. `{ mount }` draws a diagram
inside an element instead of filling the page, without a bar; documents use
this for fenced `mermaid` blocks.

### Charts: `arakun.chart({ type, title, unit, labels, series })`

Bar, line, area and pie, plus `arakun.stat` tiles and `arakun.dashboard` to lay
several out. Drawn as SVG in the look's colors, with a legend, axis labels and
values on hover. The arrow keys reach every point, and a table of the numbers
is in the page for screen readers. A chart exports itself as SVG and PNG.

### Documents and slides: `arakun.doc(markdown)` and `arakun.slides(markdown)`

Markdown rendered in the look: headings, lists, tables, code, images, and
fenced `chart` / `mermaid` blocks drawn by the kit. The parser is the kit's
own, a CommonMark subset, and passes no HTML through: Markdown may come from
anywhere. The comfortable place for the text is a
`<script type="text/markdown" id="…">`, given as `"#id"`. `slides` splits on
lines that are exactly `---`, one slide per screen on a 16:9 stage, with arrow
keys, the place kept in the address (`#3`), and previous, next and "3 / 12" in
the bar where a guided scene has its steps. Slides have no Guide mode of their
own. Both print cleanly and light (the browser's Save as PDF).

For these kinds `arakun.capture({ width })` is the page without the bar, and
for slides `arakun.capture({ width, slide })` one slide. `arakun.kind` says
`"chart"`, `"dashboard"`, `"doc"` or `"slides"`.

## The app

- `core/src/browser`: `BrowserView::bare(url, …)`, a view with no toolbar, for
  pages the app owns.
- `src/artifacts/`: `server.rs` (the loopback server), `list.rs` (reading
  `artifacts/`: title and description), `ask.rs` (prompts for New and
  Change), `export.rs` (inlining), `cli.rs`, `starters.rs` (examples that ship
  with Arakun).
- `src/artifacts_view.rs`: the tab. A list of artifacts, New, Change, Reload,
  Open in browser, Export HTML and PNG, and the page.
- `arakun artifact`: `list`, `check <file>` (no title, missing files, what it
  loads from the network), `url <file>` (its address in the running app, for
  `arakun page open`, `screenshot` and `console`), `export <file> [--out]`,
  `docs`, `example [name]`. A sandboxed agent cannot ask for the address.

## The pull requests

1. `refactor(browser)`: the bare page host.
2. `feat(artifacts)`: the tab, the server, HTML and PNG export, the command.
   The Isometric tab stays beside it.
3. `feat(artifacts)`: the kit with scenes (ARAKUN-64).
4. On 3, side by side: diagrams (ARAKUN-63); charts, documents and slides; and
   the port of the old scenes with the removal of `src/iso` (ARAKUN-448). That
   one also draws scenes without WebGL and adds the animated SVG export, and
   moves the kit's examples into `artifacts/`, where the tab's starters and
   the website's illustrations both come from.

## Not in this work

- The share server itself, accounts, links and comments.
- An editor for artifacts in the tab.
- Shipping the tab on by default; ARAKUN-28 decides what the default build shows.
