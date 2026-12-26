// The logo as the Apple targets' image sets, written at prebuild from
// assets/brand so no drawing is copied into the repository twice. The plugin's
// own `images` would write an SVG under a .png name at its full size, and iOS
// may refuse to start a Live Activity whose image is larger than its place
// there. These are vectors, with the size they are shown at as their own.
const fs = require("fs");
const path = require("path");

const BRAND = path.join(__dirname, "..", "..", "assets", "brand");

/** `svg` with `width` points as its own size, in its viewBox's proportions. */
function sized(svg, width) {
  const [, box] = /<svg[^>]*\sviewBox="([^"]+)"/.exec(svg) ?? [];
  if (!box) throw new Error("The drawing has no viewBox.");
  const [, , w, h] = box.split(/\s+/).map(Number);
  return svg.replace("<svg", `<svg width="${width}" height="${+((width * h) / w).toFixed(2)}"`);
}

/** Writes each of `images`, `{ name: [file of assets/brand, width in points] }`, to `<targetDir>/Assets.xcassets`. */
function images(targetDir, images, source = BRAND) {
  for (const [name, [file, width]] of Object.entries(images)) {
    const out = path.join(targetDir, "Assets.xcassets", `${name}.imageset`);
    fs.mkdirSync(out, { recursive: true });
    fs.writeFileSync(path.join(out, `${name}.svg`), sized(fs.readFileSync(path.join(source, file), "utf8"), width));
    const contents = {
      images: [{ filename: `${name}.svg`, idiom: "universal" }],
      info: { author: "expo", version: 1 },
      properties: { "preserves-vector-representation": true },
    };
    fs.writeFileSync(path.join(out, "Contents.json"), JSON.stringify(contents, null, 2));
  }
}

module.exports = { images, sized };
