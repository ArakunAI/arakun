// SPDX-License-Identifier: AGPL-3.0-only
// The control bar the kit draws over the page's bottom edge. It is the
// page's own, so a shared artifact has the same controls in any browser.
// An artifact kind asks for the controls it needs; nothing here knows what
// they do.

import { loadFonts, MONO, SANS } from "./fonts.js";

// 16 px icons, drawn with the current color. Paths only: no icon font.
const ICONS = {
  play: '<path d="M5 3.2v9.6L12.6 8z" fill="currentColor" stroke="none"/>',
  pause: '<path d="M4.5 3h2.4v10H4.5zM9.1 3h2.4v10H9.1z" fill="currentColor" stroke="none"/>',
  prev: '<path d="M9.5 3.5 5 8l4.5 4.5"/>',
  next: '<path d="M6.5 3.5 11 8l-4.5 4.5"/>',
  look: '<circle cx="8" cy="8" r="5.2"/><path d="M8 2.8a5.2 5.2 0 0 1 0 10.4z" fill="currentColor" stroke="none"/>',
  line: '<path d="M8 2 13.2 5v6L8 14 2.8 11V5zM2.8 5 8 8l5.2-3M8 8v6"/>',
  lit: '<path d="M8 2 13.2 5v6L8 14 2.8 11V5z"/><path d="M8 8l5.2-3v6L8 14z" fill="currentColor" stroke="none"/><path d="M2.8 5 8 8"/>',
  camera: '<path d="M2.5 6V3.5a1 1 0 0 1 1-1H6M10 2.5h2.5a1 1 0 0 1 1 1V6M13.5 10v2.5a1 1 0 0 1-1 1H10M6 13.5H3.5a1 1 0 0 1-1-1V10"/><circle cx="8" cy="8" r="1.6"/>',
  export: '<path d="M8 2.5v7.5M4.8 7 8 10.2 11.2 7M3 13.3h10"/>',
  notes: '<rect x="2.5" y="2.5" width="11" height="11" rx="1"/><path d="M5 6h6M5 8.5h6M5 11h3.5"/>',
  grid: '<rect x="2.5" y="2.5" width="4.5" height="4.5" rx=".8"/><rect x="9" y="2.5" width="4.5" height="4.5" rx=".8"/><rect x="2.5" y="9" width="4.5" height="4.5" rx=".8"/><rect x="9" y="9" width="4.5" height="4.5" rx=".8"/>',
  full: '<path d="M2.5 6V3.5a1 1 0 0 1 1-1H6M10 2.5h2.5a1 1 0 0 1 1 1V6M13.5 10v2.5a1 1 0 0 1-1 1H10M6 13.5H3.5a1 1 0 0 1-1-1V10"/>',
};

const CSS = `
:host{position:fixed;left:0;right:0;bottom:0;z-index:2147483000;display:block;
  font:400 12px/1 ${SANS};color:var(--ink);-webkit-font-smoothing:antialiased}
:host([hidden]){display:none}
.bar{display:flex;align-items:center;gap:4px;height:44px;padding:0 10px;box-sizing:border-box;
  background:color-mix(in srgb,var(--ground) 88%,transparent);
  -webkit-backdrop-filter:blur(10px);backdrop-filter:blur(10px);border-top:1px solid var(--line)}
.grow{flex:1 1 0;min-width:0;display:flex;align-items:center;gap:4px}
.sep{flex:none;width:1px;height:16px;margin:0 4px;background:var(--line)}
button{all:unset;box-sizing:border-box;display:inline-flex;align-items:center;justify-content:center;
  gap:6px;flex:none;height:28px;min-width:28px;padding:0 6px;border-radius:6px;color:var(--mute);
  cursor:pointer;user-select:none;-webkit-user-select:none;white-space:nowrap;
  transition:background-color .12s ease-out,color .12s ease-out}
button:hover{color:var(--ink);background:var(--raised)}
button:active{background:var(--line)}
button:focus-visible,input:focus-visible{outline:2px solid var(--accent);outline-offset:1px}
button[aria-pressed="true"],button[aria-checked="true"]{color:var(--ink)}
button[disabled]{opacity:.4;cursor:default;pointer-events:none}
button[aria-disabled="true"]{opacity:.55;cursor:default}
svg{flex:none;width:16px;height:16px;fill:none;stroke:currentColor;stroke-width:1.4;
  stroke-linecap:round;stroke-linejoin:round}
.seg{display:inline-flex;flex:none;padding:2px;gap:2px;border-radius:8px;border:1px solid var(--line)}
.seg button{height:22px;padding:0 8px;border-radius:5px}
.seg button[aria-checked="true"]{background:var(--line)}
.readout{flex:none;padding:0 6px;font:400 11px/1 ${MONO};color:var(--mute);
  font-variant-numeric:tabular-nums;white-space:nowrap}
.readout.step{font:400 12px/1 ${SANS};color:var(--ink);min-width:86px;text-align:center}
input[type=range]{all:unset;box-sizing:border-box;flex:1 1 0;min-width:48px;height:28px;margin:0 6px;
  cursor:pointer;border-radius:4px;
  background:linear-gradient(var(--ink),var(--ink)) 0/calc(var(--p,0)*100%) 2px no-repeat,
    linear-gradient(var(--line),var(--line)) 0/100% 2px no-repeat}
input[type=range]::-webkit-slider-thumb{-webkit-appearance:none;appearance:none;width:10px;height:10px;
  border-radius:50%;background:var(--ink);border:0}
input[type=range]::-moz-range-thumb{width:10px;height:10px;border-radius:50%;background:var(--ink);border:0}
input[type=range]::-moz-range-track{background:none}
.menu{position:relative;flex:none}
.items{position:absolute;right:0;bottom:36px;min-width:168px;padding:4px;border-radius:8px;
  display:flex;flex-direction:column;background:var(--ground);border:1px solid var(--line);
  box-shadow:0 8px 24px rgb(0 0 0 / .22)}
.items[hidden]{display:none}
.items button{justify-content:flex-start;width:100%;padding:0 10px;color:var(--ink)}
.items button[role=menuitemradio]::after{content:"";width:12px;margin-left:auto;padding-left:12px;text-align:right}
.items button[aria-checked="true"]::after{content:"✓";color:var(--accent)}
.items .rule{height:1px;margin:4px 6px;background:var(--line)}
.swatch{flex:none;display:inline-flex;align-items:center;justify-content:center;width:16px;height:16px;
  box-sizing:border-box;border-radius:50%;border:1px solid var(--line)}
.swatch i{width:6px;height:6px;border-radius:50%}
.panel{position:absolute;right:0;bottom:36px;width:232px;padding:12px;border-radius:8px;box-sizing:border-box;
  display:flex;flex-direction:column;gap:10px;background:var(--ground);border:1px solid var(--line);
  box-shadow:0 8px 24px rgb(0 0 0 / .22);color:var(--ink)}
.panel[hidden]{display:none}
.panel h2{margin:0;font:500 12px/1.3 ${SANS}}
.panel label{display:flex;align-items:center;justify-content:space-between;gap:12px}
.panel input[type=color]{width:44px;height:24px;padding:0;border:1px solid var(--line);border-radius:5px;
  background:none;cursor:pointer}
.panel .row{display:flex;justify-content:flex-end;gap:4px}
.panel .row .grow{flex:1}
.panel .primary{color:var(--on-accent);background:var(--accent)}
.panel .primary:hover{color:var(--on-accent);background:color-mix(in srgb,var(--accent) 86%,var(--ink))}
.items .hint{margin-left:auto;padding-left:16px;font:400 11px/1 ${MONO};color:var(--mute)}
.toast{position:absolute;right:10px;bottom:52px;padding:8px 10px;border-radius:6px;
  background:var(--ground);border:1px solid var(--line);color:var(--ink)}
.toast[hidden]{display:none}
[hidden]{display:none !important}
@media (max-width:560px){.narrow-hide{display:none}}
@media (prefers-reduced-motion:reduce){button{transition:none}}
`;

function el(tag, attrs = {}, ...children) {
  const node = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (k === "class") node.className = v;
    else if (v !== null && v !== undefined && v !== false) node.setAttribute(k, v === true ? "" : v);
  }
  node.append(...children);
  return node;
}

function icon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("aria-hidden", "true");
  svg.innerHTML = ICONS[name] ?? "";
  return svg;
}

/**
 * Makes the bar. With `?chrome=0` it is built the same and stays hidden, so
 * an artifact need not care.
 */
export function createChrome() {
  loadFonts();
  const host = el("div", { "data-arakun": "chrome" });
  const shadow = host.attachShadow({ mode: "open" });
  const style = el("style");
  style.textContent = CSS;
  const bar = el("div", { class: "bar", role: "toolbar", "aria-label": "Artifact controls" });
  const toast = el("div", { class: "toast", role: "status", hidden: true });
  shadow.append(style, bar, toast);
  const off = new URLSearchParams(location.search).get("chrome") === "0";
  host.hidden = off;
  document.body.append(host);
  let toastTimer = 0;

  /** A handle on a control: `el`, and `show(bool)`. */
  const handle = (node, extra = {}) => ({
    el: node,
    show(on) {
      node.hidden = !on;
    },
    ...extra,
  });

  const api = {
    host,
    /** Pixels the bar covers at the bottom of the page. */
    get height() {
      return host.hidden ? 0 : 44;
    },
    /** Hides the bar while a capture of the page runs. */
    setHidden(on) {
      host.hidden = on || off;
    },
    /** Whether a key event came from one of the bar's own controls. */
    owns(event) {
      const target = event.composedPath?.()[0];
      return target instanceof Element && shadow.contains(target);
    },
    /** A short message above the bar: what an export did. */
    toast(text) {
      toast.textContent = text;
      toast.hidden = false;
      clearTimeout(toastTimer);
      toastTimer = setTimeout(() => (toast.hidden = true), 2400);
    },

    /** A button with an icon, a text, or both. `label` is its name. */
    button({ label, icon: name = null, text = null, onClick, parent = bar, narrowHide = false }) {
      const b = el("button", { type: "button", "aria-label": label, title: label });
      if (narrowHide) b.classList.add("narrow-hide");
      const draw = (iconName, t) => b.replaceChildren(...[iconName && icon(iconName), t].filter(Boolean));
      draw(name, text);
      b.addEventListener("click", onClick);
      parent.append(b);
      return handle(b, {
        set({ label: l, icon: i = name, text: t = text, pressed }) {
          if (l) {
            b.setAttribute("aria-label", l);
            b.title = l;
          }
          draw(i, t);
          if (pressed !== undefined) b.setAttribute("aria-pressed", String(pressed));
        },
      });
    },

    /** One choice out of a few, as a row of buttons. */
    segmented({ label, options, value, onChange, narrowHide = false }) {
      const group = el("div", { class: "seg", role: "radiogroup", "aria-label": label });
      if (narrowHide) group.classList.add("narrow-hide");
      const buttons = options.map((o) => {
        const b = el("button", { type: "button", role: "radio", "aria-checked": "false" }, o.label);
        b.addEventListener("click", () => {
          set(o.value);
          onChange(o.value);
        });
        group.append(b);
        return b;
      });
      const set = (v) =>
        buttons.forEach((b, i) => b.setAttribute("aria-checked", String(options[i].value === v)));
      set(value);
      bar.append(group);
      return handle(group, { set });
    },

    /** A 0..1 slider that fills the room left in the bar. */
    slider({ label, onInput, describe = null }) {
      const input = el("input", {
        type: "range",
        min: "0",
        max: "1000",
        step: "1",
        value: "0",
        "aria-label": label,
      });
      input.addEventListener("input", () => {
        input.style.setProperty("--p", String(input.value / 1000));
        onInput(input.value / 1000);
      });
      bar.append(input);
      return handle(input, {
        set(v) {
          // Writing the value while it is dragged would fight the pointer.
          const p = String(Math.round(v * 1000));
          if (input.value !== p) input.value = p;
          input.style.setProperty("--p", String(v));
          if (describe) input.setAttribute("aria-valuetext", describe(v));
        },
      });
    },

    /** A short text that changes: the time, the step. */
    readout({ className = "", narrowHide = false } = {}) {
      const span = el("span", { class: `readout ${className}`, "aria-live": "off" });
      if (narrowHide) span.classList.add("narrow-hide");
      bar.append(span);
      let last = "";
      return handle(span, {
        set(text) {
          if (text !== last) span.textContent = last = text;
        },
      });
    },

    /** Empty room that pushes what follows to the right. */
    spacer() {
      const s = el("span", { class: "grow", "aria-hidden": "true" });
      bar.append(s);
      return handle(s);
    },

    separator() {
      const s = el("span", { class: "sep", "aria-hidden": "true" });
      bar.append(s);
      return handle(s);
    },

    /**
     * A button that opens a small menu upward. An item is `{ label, hint,
     * onSelect }`; with `checked` it is one choice of a group, and `swatch`
     * (`{ ground, ink, accent }`) shows a look's colors before the label.
     * `{ rule: true }` is a line between groups. `setItems` replaces them.
     */
    menu({ label, icon: name, items }) {
      const wrap = el("div", { class: "menu" });
      const list = el("div", { class: "items", role: "menu", "aria-label": label, hidden: true });
      const open = (on) => {
        list.hidden = !on;
        trigger.el.setAttribute("aria-expanded", String(on));
        if (on) (list.querySelector('button[aria-checked="true"]:not([hidden])') ?? list.querySelector("button:not([hidden])"))?.focus();
      };
      const trigger = api.button({
        label,
        icon: name,
        parent: wrap,
        onClick: () => open(list.hidden),
      });
      trigger.el.setAttribute("aria-haspopup", "menu");
      trigger.el.setAttribute("aria-expanded", "false");
      const entry = (item) => {
        if (item.rule) {
          const r = el("div", { class: "rule", role: "separator" });
          list.append(r);
          return handle(r);
        }
        const radio = item.checked !== undefined;
        const b = el("button", { type: "button", role: radio ? "menuitemradio" : "menuitem" });
        if (radio) b.setAttribute("aria-checked", String(Boolean(item.checked)));
        if (item.swatch) {
          const dot = el("i");
          dot.style.background = item.swatch.accent;
          const sw = el("span", { class: "swatch", "aria-hidden": "true" }, dot);
          sw.style.background = item.swatch.ground;
          sw.style.borderColor = item.swatch.ink;
          b.append(sw);
        }
        b.append(item.label);
        if (item.hint) b.append(el("span", { class: "hint" }, item.hint));
        b.addEventListener("click", () => {
          open(false);
          trigger.el.focus();
          item.onSelect();
        });
        list.append(b);
        return handle(b);
      };
      const me = handle(wrap, {
        items: items.map(entry),
        trigger,
        setItems(next) {
          list.replaceChildren();
          me.items = next.map(entry);
        },
      });
      list.addEventListener("keydown", (e) => {
        const shown = [...list.querySelectorAll("button:not([hidden])")];
        const i = shown.indexOf(shadow.activeElement);
        if (e.key === "ArrowDown" || e.key === "ArrowUp") {
          e.preventDefault();
          e.stopPropagation();
          shown[(i + (e.key === "ArrowDown" ? 1 : shown.length - 1)) % shown.length]?.focus();
        } else if (e.key === "Escape") {
          e.stopPropagation();
          open(false);
          trigger.el.focus();
        }
      });
      // A click anywhere else closes it.
      addEventListener("pointerdown", (e) => {
        if (!list.hidden && !e.composedPath().includes(wrap)) open(false);
      });
      wrap.append(list);
      bar.append(wrap);
      return me;
    },

    /**
     * A small dialog above the bar, next to `anchor` (a control's `el`). Its
     * content goes in `body`. Escape calls `onCancel`; a click elsewhere
     * calls `onDismiss`. Both close it.
     */
    panel({ label, anchor, onCancel = () => {}, onDismiss = () => {} }) {
      // tabindex: a click on its padding keeps focus here, so Escape still cancels.
      const box = el("div", { class: "panel", role: "dialog", "aria-label": label, tabindex: "-1", hidden: true });
      const close = () => {
        box.hidden = true;
      };
      const api2 = {
        body: box,
        get open() {
          return !box.hidden;
        },
        show() {
          box.hidden = false;
          box.querySelector("input,button")?.focus();
        },
        close,
      };
      box.addEventListener("keydown", (e) => {
        if (e.key === "Escape") {
          close();
          onCancel();
          anchor.querySelector("button")?.focus();
        }
        // Keys typed here are not the page's: no step or play on space.
        e.stopPropagation();
      });
      addEventListener("pointerdown", (e) => {
        if (!box.hidden && !e.composedPath().includes(box)) {
          close();
          onDismiss();
        }
      });
      anchor.append(box);
      return api2;
    },
  };
  return api;
}
