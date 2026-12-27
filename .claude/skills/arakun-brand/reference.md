# Brand tokens

CSS values for a page, a docs site or another surface the studio does not draw.
For a graphic, use `create_design` instead.

The [guidelines](https://brand.arakun.ai/guidelines) set the ground, text,
muted, line, amber, ink and cream colors, the fonts, and the tracking and line
height of display and lead text. `get_brand_guidelines` returns them; if a value
here differs, change it here.

The guidelines do not list the rest: the status and chart colors, the raised,
deep and light surfaces, the text sizes, the spacing and the corners. Those come
from the earlier brand book, which is offline.

## CSS

Paste this into a page or a docs site. Dark is the default;
`data-theme="light"` on `<html>` switches to light. The app's own
palettes (Graphite, Midnight, Forest, Rosé, Arakun Night) are left out: they
describe the app, not the brand.

```css
:root {
  /* Surfaces and text, dark. In the guidelines: ground, line, text and muted. */
  --color-ground: #0b0b0b;      /* page background */
  --color-raised: #161616;      /* cards, dialogs, menus */
  --color-deep: #050505;        /* stages, wells, code */
  --color-line: #2b2b2b;        /* borders and hairlines */
  --color-text: #f2f2f2;        /* body and titles, 17.6:1 */
  --color-text-muted: #a3a3a3;  /* secondary text, 7.8:1 */
  --color-text-faint: #737373;  /* captions, 4.2:1 */

  /* The one accent */
  --color-accent: #ffb547;      /* one thing per design, about 5% */
  --color-accent-ink: #ffb547;  /* amber as text or a thin line */
  --color-on-accent: #151515;   /* text on an amber fill */

  /* Fixed brand colors, the same in both themes */
  --color-brand-black: #0b0b0b;
  --color-brand-white: #ffffff;
  --color-brand-amber: #ffb547;
  --color-brand-ink: #151515;   /* mask, tile, text on amber */
  --color-brand-cream: #f1efe8; /* logo only: face */

  /* Status: state only, always with a word */
  --color-success: #3fb950;     /* passed, open PR */
  --color-error: #f85149;       /* failed, closed PR */
  --color-attention: #d29922;   /* running, queued, flaky */
  --color-link: #86a6f2;        /* links, work in progress */
  --color-warn: #fde047;        /* warnings, always with an icon */
  --color-merged: #a371f7;
  --color-draft: #9198a1;
  --color-danger: #e81123;      /* destructive buttons only */

  /* Type */
  --font-sans: "Geist", system-ui, sans-serif;
  --font-mono: "Geist Mono", ui-monospace, monospace;
  --text-xl: 16px;              /* body on pages and docs */
  --text-2xl: 28px;             /* section subheads */
  --text-3xl: 40px;             /* section titles */
  --text-display: 72px;         /* covers and heroes */
  --leading-display: 1;
  --leading-lead: 1.35;
  --leading-normal: 1.55;
  --tracking-display: -0.04em;
  --tracking-wordmark: -0.045em; /* "Arakun" next to the mark */

  /* Shape */
  --radius-sm: 4px;             /* chips, kbd */
  --radius-md: 8px;             /* buttons, inputs */
  --radius-lg: 12px;            /* cards, popovers */
  --radius-xl: 16px;            /* dialogs */
  --radius-tile: 23.5%;         /* app icon tile: 46 of 196 units */
}

[data-theme="light"] {
  --color-ground: #ffffff;
  --color-raised: #f7f7f7;
  --color-deep: #f2f2f2;
  --color-line: #dcdcdc;
  --color-text: #0b0b0b;        /* 19.7:1 */
  --color-text-muted: #595959;  /* 7:1 */
  --color-text-faint: #757575;  /* 4.6:1 */
  --color-accent-ink: #995c00;  /* 5.4:1 on white */
  --color-success: #1a7f37;
  --color-error: #cf222e;
  --color-attention: #9a6700;
  --color-link: #3b5fc0;
}
```

Spacing runs on a 4 px grid: 4, 8, 12, 16, 24, 32, 48, 64, 96.

Chart and category colors, in order: blue `#86a6f2`, amber `#ffb547`, green
`#6fd3a0`, violet `#b394f5`, coral `#f5826f`, cyan `#5cc8db`, rose `#ee8fc0`,
sand `#d9c27e`. Line-iso illustrations add paper shade `#dcd9cf` (left walls)
and paper shadow `#c3bfb3` (right walls).

## Icons and controls outside the app

- Line icons from `assets/icons`: outlined, 1.75 stroke, rounded caps on a
  24 px grid, drawn at 16-20 px. Never filled, never two-tone.
- Icons sit in the muted text color and turn to the text color on hover.
- Never carry meaning by color alone; a state is a dot plus a word.
- One amber button per view.
