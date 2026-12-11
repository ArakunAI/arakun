// https://docs.expo.dev/guides/customizing-metro/
const path = require("node:path");
const { getDefaultConfig } = require("expo/metro-config");

const config = getDefaultConfig(__dirname);

// The fonts and the raccoon's drawing are read from the repository's assets/
// folder, which the desktop and the other apps share, not copied in here.
config.watchFolders = [...(config.watchFolders ?? []), path.resolve(__dirname, "../assets")];
// What those files import comes from this app's packages, not from beside them.
config.resolver.nodeModulesPaths = [path.resolve(__dirname, "node_modules")];

module.exports = config;
