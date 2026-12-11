const fs = require("fs");
const os = require("os");
const path = require("path");

const { googleServices, writeGoogleServices } = require("./google-services");

const env = { ARAKUN_FCM_PROJECT_ID: "arakun-app", ARAKUN_FCM_APP_ID: "1:42:android:ab", ARAKUN_FCM_API_KEY: "AIza_x-y", ARAKUN_FCM_SENDER_ID: "42" };

describe("google-services.json", () => {
  it("is made from the four variables, for the app's package", () => {
    const g = googleServices(env, "com.arakun.app");
    expect(g.project_info).toEqual({ project_number: "42", project_id: "arakun-app" });
    expect(g.client[0].client_info).toEqual({ mobilesdk_app_id: "1:42:android:ab", android_client_info: { package_name: "com.arakun.app" } });
    expect(g.client[0].api_key).toEqual([{ current_key: "AIza_x-y" }]);
  });

  it("is not made while one is missing", () => {
    expect(googleServices({ ...env, ARAKUN_FCM_API_KEY: "" }, "com.arakun.app")).toBeNull();
    expect(writeGoogleServices({}, "com.arakun.app")).toBeNull();
  });

  it("keeps only the characters the values hold", () => {
    expect(googleServices({ ...env, ARAKUN_FCM_PROJECT_ID: 'a"b}' }, "p").project_info.project_id).toBe("ab");
  });

  it("is written where app.config.ts points", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "fcm-"));
    const rel = writeGoogleServices(env, "com.arakun.app", dir);
    expect(JSON.parse(fs.readFileSync(path.resolve(__dirname, "..", rel), "utf8")).project_info.project_id).toBe("arakun-app");
  });
});
