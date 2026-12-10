// Firebase Cloud Messaging, which brings Android its notices, set up from the
// ARAKUN_FCM_* variables (the release environment's, as android-release.yml
// passes them) rather than from a google-services.json kept in the
// repository. Without them the app builds, and says notices are not
// available on this phone.
const fs = require("fs");
const path = require("path");

const FIELDS = { projectId: "ARAKUN_FCM_PROJECT_ID", appId: "ARAKUN_FCM_APP_ID", apiKey: "ARAKUN_FCM_API_KEY", senderId: "ARAKUN_FCM_SENDER_ID" };

/** The file Firebase reads, from `env`; null when any value is missing. */
function googleServices(env, packageName) {
  // Only the characters these hold, so a stray quote cannot break the file.
  const v = Object.fromEntries(Object.entries(FIELDS).map(([k, name]) => [k, (env[name] || "").replace(/[^A-Za-z0-9_:.@-]/g, "")]));
  if (Object.values(v).some((x) => !x)) return null;
  return {
    project_info: { project_number: v.senderId, project_id: v.projectId },
    client: [
      {
        client_info: { mobilesdk_app_id: v.appId, android_client_info: { package_name: packageName } },
        api_key: [{ current_key: v.apiKey }],
      },
    ],
    configuration_version: "1",
  };
}

/** Writes it under .generated/ (not committed) and gives its path, or null without the variables. */
function writeGoogleServices(env, packageName, dir = path.join(__dirname, "..", ".generated")) {
  const json = googleServices(env, packageName);
  if (!json) return null;
  fs.mkdirSync(dir, { recursive: true });
  const file = path.join(dir, "google-services.json");
  fs.writeFileSync(file, JSON.stringify(json, null, 2) + "\n");
  return path.relative(path.join(__dirname, ".."), file);
}

module.exports = { googleServices, writeGoogleServices };
