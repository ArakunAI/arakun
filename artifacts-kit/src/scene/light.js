// SPDX-License-Identifier: AGPL-3.0-only

/** Where the light comes from, in world axes: high, from the screen's upper left. */
export const LIGHT = (() => {
  const v = [-0.35, 0.45, 1];
  const l = Math.hypot(...v);
  return v.map((x) => x / l);
})();
