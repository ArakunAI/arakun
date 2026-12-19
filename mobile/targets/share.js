// Gives a widget target the Swift it shares with the watch app. Each target is
// a folder Xcode compiles whole, and a file can live in one folder only, so a
// target's expo-target.config.js copies what it needs from targets/watch into
// its own `Shared` folder at prebuild (ignored by git, like the asset catalog
// the plugin writes beside it). The plugin's own `_shared` folder would link
// the files into the iOS app as well, which has no use for them.
const fs = require("fs");
const path = require("path");

const SOURCE = path.join(__dirname, "watch");
const NOTE = "// Copied from targets/watch at prebuild (targets/share.js). Edit it there.\n";

/** Copies `files` of targets/watch into `<targetDir>/Shared`, and removes what is no longer listed. */
module.exports = function share(targetDir, files, source = SOURCE) {
  const out = path.join(targetDir, "Shared");
  fs.mkdirSync(out, { recursive: true });
  for (const old of fs.readdirSync(out)) {
    if (!files.includes(old)) fs.rmSync(path.join(out, old));
  }
  for (const file of files) {
    const text = NOTE + fs.readFileSync(path.join(source, file), "utf8");
    const to = path.join(out, file);
    // Left alone when it is current, so a prebuild does not rebuild the target for nothing.
    if (!fs.existsSync(to) || fs.readFileSync(to, "utf8") !== text) fs.writeFileSync(to, text);
  }
};
