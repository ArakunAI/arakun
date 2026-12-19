// design/tokens.json's colors as the Apple targets' color sets, read at
// prebuild so no color is written in Swift by hand.
const tokens = require("../../design/tokens.json");

/** "#rrggbb", or rgba() for ["#rrggbb", alpha], as the plugin's color sets read them. */
function css(value) {
  if (!Array.isArray(value)) return value;
  const [hex, alpha] = value;
  const n = parseInt(hex.slice(1), 16);
  return `rgba(${n >> 16}, ${(n >> 8) & 255}, ${n & 255}, ${alpha})`;
}

/** "text-subtle" as "textSubtle", the name Swift reads it by. */
const camel = (name) => name.replace(/-(\w)/g, (_, c) => c.toUpperCase());

/** The dark colors `names`, for a watch: a watch is always dark. */
const dark = (names) => Object.fromEntries(names.map((n) => [camel(n), css(tokens.color.dark[n])]));

/** The colors `names` in light and dark, for what follows the phone's appearance. */
const both = (names) => Object.fromEntries(names.map((n) => [camel(n), { light: css(tokens.color.light[n]), dark: css(tokens.color.dark[n]) }]));

module.exports = { tokens, css, camel, dark, both };
