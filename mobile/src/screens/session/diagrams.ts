// Charts and flowcharts from ```chart and ```mermaid blocks, drawn by the
// phone page's own diagrams.js (the desktop's rules, as inline SVG), so the
// two draw the same. The SVG is shown in a web view, styled from the theme.

// A plain script that also exports itself as CommonJS; metro.config.js lets
// the bundle read it from phone/public.
import * as diagramsJs from "../../../../phone/public/diagrams.js";

import { fontName, type Theme } from "../../theme";

interface DiagramsApi {
  /** The HTML card for a fenced block, or null when it is not a drawing. */
  render(lang: string, text: string): string | null;
}

const DIAGRAMS = diagramsJs as unknown as DiagramsApi;

export interface Drawing {
  /** "Chart" or "Diagram". */
  kind: string;
  /** Its title, else its kind. */
  title: string;
  /** What it is, in a few words: "Chart · 4 groups". */
  caption: string;
  /** The card's HTML, footer and all; the page hides what the screen draws itself. */
  html: string;
}

const UNESCAPE: Record<string, string> = { "&amp;": "&", "&lt;": "<", "&gt;": ">", "&quot;": '"', "&#39;": "'" };
const unescape = (s: string) => s.replace(/&(?:amp|lt|gt|quot|#39);/g, (m) => UNESCAPE[m]);
const attr = (html: string, re: RegExp) => unescape(html.match(re)?.[1] ?? "");

/** A fenced block as a drawing, or null to leave it as code. */
export function drawing(lang: string, code: string): Drawing | null {
  let html: string | null = null;
  try {
    html = DIAGRAMS.render(lang, code);
  } catch {
    // Text it could not read: the block stays code.
    return null;
  }
  if (!html) return null;
  const kind = attr(html, /data-back="([^"]*)"/) || "Diagram";
  return { kind, title: attr(html, /data-title="([^"]*)"/) || kind, caption: attr(html, /class="dgcap">([^<]*)</), html };
}

/**
 * The page a drawing is shown in: the phone page's diagram styles
 * (markdown.css) on the theme's colors and sizes. `full` lets a flowchart
 * take the width it needs, as the phone page's full-screen view does.
 */
export function drawingPage(d: Drawing, theme: Theme, full = false): string {
  const c = theme.color;
  const vars = [
    `--sheet:${c.sheet}`,
    `--raised:${c.raised}`,
    `--text:${c.text}`,
    `--muted:${c.textMuted}`,
    `--subtle:${c.textSubtle}`,
    `--faint:${c.textFaint}`,
    `--border:${c.border}`,
    `--line:${c.borderSubtle}`,
    `--hover:${c.fillHover}`,
    `--r:${theme.radius.sm}px`,
    `--xs:${theme.text.xs}px`,
    `--sm:${theme.text.sm}px`,
    `--md:${theme.text.md}px`,
    `--big:${theme.text.pageBody}px`,
    `--sans:"${fontName("sans", "400")}",system-ui,sans-serif`,
    `--mono:"${fontName("mono", "400")}",ui-monospace,monospace`,
  ].join(";");
  const css = `
.diagram{${vars};font-family:var(--sans);color:var(--text)}
.dgsrc,.dgfoot{display:none}
.dgview{min-width:0}
.dghead{display:flex;align-items:baseline;justify-content:space-between;gap:12px;padding:12px 14px 0}
.dgtitle{font-size:var(--md);font-weight:500;color:var(--text);min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.dgunit{font-family:var(--mono);font-size:var(--xs);color:var(--faint);flex:none}
.dglegend{display:flex;flex-wrap:wrap;gap:4px 14px;padding:8px 14px 0;font-size:var(--sm);color:var(--subtle)}
.dglegend span,.dgrow{display:flex;align-items:center;gap:6px;min-width:0}
.dglegend i,.dgrow i{width:8px;height:8px;border-radius:var(--r);flex:none}
.dgbody{padding:14px}
.dgsvg{display:block;width:100%;height:auto;max-width:100%;margin:0 auto;overflow:visible}
.dgflow{max-width:var(--dgw)}
.dgsvg text{font-family:var(--sans);font-size:var(--xs);fill:var(--subtle)}
.dgsvg .dglabel{font-size:var(--sm);fill:var(--muted)}
.dgsvg .dgtotal{font-size:var(--big);font-weight:600;fill:var(--text)}
.dgsvg .dgnl{font-size:var(--md);fill:var(--text)}
.dgsvg .dgel{font-family:var(--mono);font-size:var(--xs);fill:var(--subtle)}
.dgaxis{stroke:var(--border);stroke-width:1}
.dggrid{stroke:var(--line);stroke-width:1}
.dgtrack{fill:var(--hover)}
.dgdot{fill:var(--sheet)}
.dgnode{fill:var(--raised);stroke:var(--border);stroke-width:1}
.dgedge{fill:none;stroke:var(--faint);stroke-width:1.25}
.dgedge.thick{stroke-width:2.5}
.dgedge.dotted{stroke-dasharray:4 4}
.dgarrow{fill:var(--subtle)}
.dgpill{fill:var(--sheet)}
.dgpiewrap{display:flex;align-items:center;gap:18px}
.dgpie{width:132px;flex:none;margin:0}
.dglist{flex:1;min-width:0;display:flex;flex-direction:column;gap:6px;font-size:var(--md)}
.dgname{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;color:var(--muted)}
.dgval{color:var(--subtle);flex:none}
.dgpct{width:36px;text-align:right;color:var(--faint);flex:none}
${full ? ".dgdiagram{min-width:max-content}.dgflow{max-width:none;width:min(max(100%,var(--dgw)),calc(var(--dgw) * 1.6))}" : ""}`;
  return `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><style>html,body{margin:0;background:transparent}${css}</style>${d.html}`;
}
