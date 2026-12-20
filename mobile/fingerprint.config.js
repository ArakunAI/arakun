// CI's iOS build (mobile-ios in .github/workflows/ci.yml) skips when a build
// with the same fingerprint already passed. The fingerprint reads only the
// target configs in targets/, not the Swift the Watch app and the widgets are
// built from, and only the ios/ folders of the autolinked modules. Each whole
// folder counts here, so a change to either builds iOS again.
/** @type {import('@expo/fingerprint').Config} */
module.exports = {
  extraSources: [
    { type: "dir", filePath: "targets", reasons: ["appleTargets"] },
    { type: "dir", filePath: "modules", reasons: ["localModules"] },
  ],
};
