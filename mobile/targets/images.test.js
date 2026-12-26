const fs = require("fs");
const os = require("os");
const path = require("path");

const { images, sized } = require("./images");

describe("sized", () => {
  it("gives a drawing its size in points, in its own proportions", () => {
    expect(sized('<svg id="a" viewBox="0 0 200 150"><path/></svg>', 20)).toBe('<svg width="20" height="15" id="a" viewBox="0 0 200 150"><path/></svg>');
  });

  it("refuses a drawing that does not say its proportions", () => {
    expect(() => sized("<svg><path/></svg>", 20)).toThrow("viewBox");
  });
});

describe("images", () => {
  it("writes the logo as vector image sets", () => {
    const target = fs.mkdtempSync(path.join(os.tmpdir(), "images-"));
    images(target, { raccoon: ["raccoon.svg", 24], appIcon: ["arakun.svg", 20] });
    const set = path.join(target, "Assets.xcassets", "raccoon.imageset");
    const contents = JSON.parse(fs.readFileSync(path.join(set, "Contents.json"), "utf8"));
    expect(contents.images).toEqual([{ filename: "raccoon.svg", idiom: "universal" }]);
    expect(contents.properties["preserves-vector-representation"]).toBe(true);
    expect(fs.readFileSync(path.join(set, "raccoon.svg"), "utf8")).toContain('width="24"');
    expect(fs.existsSync(path.join(target, "Assets.xcassets", "appIcon.imageset", "appIcon.svg"))).toBe(true);
  });
});
