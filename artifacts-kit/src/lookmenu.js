// SPDX-License-Identifier: AGPL-3.0-only
// The Look menu every artifact kind puts in its bar: each look to choose
// from, and the person's own colors.

import { CUSTOM, LOOKS, look, onLook, onLooks, removeCustomLook, setCustomLook, setLook } from "./looks.js";

const FIELDS = [
  ["ground", "Background"],
  ["ink", "Text"],
  ["accent", "Accent"],
];

const tag = (name, attrs = {}, ...children) => {
  const node = document.createElement(name);
  for (const [k, v] of Object.entries(attrs)) node.setAttribute(k, v);
  node.append(...children);
  return node;
};

/**
 * Adds the Look menu to `chrome`. It follows looks the page defines later
 * and look changes made anywhere.
 */
export function lookMenu(chrome) {
  const menu = chrome.menu({ label: "Look", icon: "look", items: [] });
  // What was on screen when the panel opened, for Cancel.
  let before = null;
  const panel = chrome.panel({
    label: "Custom colors",
    anchor: menu.el,
    onCancel: () => cancel(),
    onDismiss: () => save(),
  });
  const inputs = {};
  for (const [key, label] of FIELDS) {
    const input = tag("input", { type: "color" });
    input.addEventListener("input", () => setCustomLook(colors()));
    inputs[key] = input;
    panel.body.append(tag("label", {}, label, input));
  }
  const button = (text, onClick, cls = "") => {
    const b = tag("button", { type: "button", class: cls }, text);
    b.addEventListener("click", onClick);
    return b;
  };
  const remove = button("Remove", () => {
    panel.close();
    const to = before && before.name !== CUSTOM ? before.name : "arakun";
    before = null;
    removeCustomLook(to);
    menu.trigger.el.focus();
  });
  panel.body.prepend(tag("h2", {}, "Custom colors"));
  panel.body.append(
    tag("div", { class: "row" }, remove, tag("span", { class: "grow" }), button("Cancel", () => {
      panel.close();
      cancel();
      menu.trigger.el.focus();
    }), button("Save", () => {
      panel.close();
      save();
      menu.trigger.el.focus();
    }, "primary")),
  );

  const colors = () => Object.fromEntries(FIELDS.map(([key]) => [key, inputs[key].value]));

  function save() {
    if (!before) return;
    before = null;
    setCustomLook(colors(), { remember: true });
  }

  function cancel() {
    if (!before) return;
    const was = before;
    before = null;
    if (was.custom) setCustomLook(was.custom, { remember: false });
    else removeCustomLook(was.name);
    if (look() !== was.name) setLook(was.name);
  }

  const openPanel = () => {
    const now = LOOKS[look()];
    const own = LOOKS[CUSTOM];
    before = { name: look(), custom: own ? { ink: own.ink, ground: own.ground, accent: own.accent } : null };
    // Start from the person's colors, else from the look on screen.
    const from = own ?? now;
    for (const [key] of FIELDS) inputs[key].value = from[key];
    remove.hidden = !own;
    setCustomLook(colors());
    panel.show();
  };

  const sync = () => {
    if (panel.open) return;
    const current = look();
    const names = Object.keys(LOOKS);
    const item = (name) => ({
      label: LOOKS[name].label,
      checked: name === current,
      swatch: LOOKS[name],
      onSelect: () => setLook(name, { remember: true }),
    });
    menu.setItems([
      ...names.filter((n) => n !== CUSTOM).map(item),
      { rule: true },
      ...(LOOKS[CUSTOM] ? [item(CUSTOM)] : []),
      { label: LOOKS[CUSTOM] ? "Edit custom colors…" : "Custom colors…", onSelect: openPanel },
    ]);
    menu.trigger.set({ label: `Look: ${LOOKS[current].label}` });
  };
  onLook(sync);
  onLooks(sync);
  sync();
  return menu;
}
