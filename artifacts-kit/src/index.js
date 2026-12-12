// SPDX-License-Identifier: AGPL-3.0-only
// The kit: one script that sets `globalThis.arakun`. A page loads it with
// `<script src="/_kit/kit.js"></script>`, or has it inlined; either way it
// asks for nothing over the network and never calls back into Arakun.
//
// Shared parts (looks, fonts, the bar, host hooks) come first and know
// nothing of scenes. Each artifact kind is one more module added below.

import { chart } from "./chart/index.js";
import { dashboard, stat } from "./chart/tiles.js";
import { diagram, theDiagram } from "./diagram/index.js";
import { doc } from "./doc/index.js";
import * as host from "./host.js";
import { defineLook, LOOKS, look, onLook, setLook } from "./looks.js";
import { along, centered, clamp, ease, keyed, lerp, progress } from "./motion.js";
import { scene, theScene } from "./scene/index.js";
import * as shapes from "./scene/shapes.js";
import { slides } from "./slides/index.js";

const arakun = {
  /** The kit's version: `package.json`'s, set by the build. */
  version: KIT_VERSION,

  // ---- host hooks ----
  /** Resolves once fonts are loaded and the first frame is drawn. */
  ready: host.ready,
  /** `capture({ width, t, tau, look, render })` resolves to a PNG `data:` URL. */
  capture: host.capture,
  /** Messages of what failed, oldest first. */
  errors: host.errors,
  /** `"scene"`, `"diagram"`, `"chart"`, `"dashboard"`, `"doc"` or `"slides"` once the page has made one; `null` before. */
  get kind() {
    return host.kind();
  },

  // ---- looks ----
  /** The names of the looks to choose from: the built-in ones, then the page's and the person's own. */
  get looks() {
    return Object.keys(LOOKS);
  },
  /** The name of the look in use. */
  get look() {
    return look();
  },
  setLook: (name) => setLook(name, { remember: true }),
  /** `defineLook(name, { ink, ground, accent, dark?, series?, label? })`: a look of the artifact's own, in the Look menu. */
  defineLook,
  onLook,

  // ---- scenes ----
  scene,
  /** The page's scene once made (`play`, `pause`, `seek`, `setRender`, `orbit`, `resetCamera`, `svg`), or its diagram. */
  get current() {
    return theScene() ?? theDiagram();
  },
  top: shapes.top,
  left: shapes.left,
  right: shapes.right,
  slab: shapes.slab,
  cylinder: shapes.cylinder,
  tube: shapes.tube,
  tube_back: shapes.tube_back,
  tube_front: shapes.tube_front,
  plate: shapes.plate,
  disc: shapes.disc,
  card: shapes.card,
  ellipsoid: shapes.ellipsoid,
  sphere: shapes.sphere,
  line: shapes.line,
  text: shapes.text,
  label: shapes.label,
  shadow: shapes.shadow,
  camera: shapes.camera,
  at_screen: shapes.at_screen,
  text_width: shapes.text_width,

  // ---- charts, documents and slides ----
  /** `chart({ type, title, unit, labels, series })`: a bar, line, area or pie chart. */
  chart,
  /** `stat({ label, value, unit, delta, spark })`: one number that matters. */
  stat,
  /** `dashboard({ title, columns }, items)`: stats and charts in a grid. */
  dashboard,
  /** `doc(markdown, { toc })`: a document from Markdown. */
  doc,
  /** `slides(markdown)`: a deck from Markdown, split on lines of `---`. */
  slides,

  // ---- diagrams ----
  /** `diagram(source, options)`: Mermaid flowchart text, `"#id"` of the element holding it, or a graph. */
  diagram,

  // ---- motion ----
  keyed,
  ease,
  progress,
  lerp,
  clamp,
  along,
  centered,
};

globalThis.arakun = arakun;
// The look is on :root before the page's own script runs.
look();
