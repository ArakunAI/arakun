// https://docs.expo.dev/guides/customizing-metro/
const path = require("node:path");
const { getDefaultConfig } = require("expo/metro-config");

const config = getDefaultConfig(__dirname);

// The fonts and the raccoon's drawing are read from the repository's assets/
// folder, which the desktop and the other apps share, not copied in here.
config.watchFolders = [...(config.watchFolders ?? []), path.resolve(__dirname, "../assets")];

module.exports = config;
