import pkg from "../../package.json";
import { autocapture, clean, onlyCrashes, scrub } from "./crashReports";

describe("a crash report", () => {
  it("keeps only the crash and where it ran", () => {
    const out = clean({
      $exception_level: "fatal",
      $app_version: "0.14.0",
      $os_version: "27.2",
      $device_model: "iPhone17,1",
      $exception_steps: [{ $message: "opened a session" }],
      $locale: "nl-NL",
      $device_name: "Someone's iPhone",
      $screen_width: 402,
      anything: "else",
      $exception_list: [
        {
          type: "TypeError",
          value:
            "bad key sk-abcdefghijklmnopqrstuvwxyz0123 in /Users/someone/notes.txt",
          stacktrace: { frames: [] },
          extra: "dropped",
        },
      ],
    });
    expect(Object.keys(out).sort()).toEqual([
      "$app_version",
      "$device_model",
      "$exception_level",
      "$exception_list",
      "$os_version",
    ]);
    expect(out.$exception_list).toEqual([
      {
        type: "TypeError",
        value: "bad key <secret> in <path>",
        stacktrace: { frames: [] },
      },
    ]);
  });

  it("scrubs links, emails, paths and anything shaped like a key, and cuts it short", () => {
    expect(scrub("GET https://example.com/a?t=1 failed")).toBe(
      "GET <url> failed",
    );
    expect(scrub("for someone@example.com")).toBe("for <email>");
    expect(scrub("open ~/code/app and ./x")).toBe("open <path> and <path>");
    expect(scrub("Index out of range")).toBe("Index out of range");
    expect(scrub("a ".repeat(400))).toHaveLength(301);
  });

  it("sends nothing but crashes", () => {
    expect(
      onlyCrashes({ event: "Application Opened", properties: {} }),
    ).toBeNull();
    expect(
      onlyCrashes({ event: "$screen", properties: { $screen_name: "x" } }),
    ).toBeNull();
    expect(
      onlyCrashes({
        event: "$exception",
        properties: { $locale: "nl", $os_name: "iOS" },
      }),
    ).toEqual({ event: "$exception", properties: { $os_name: "iOS" } });
  });
});

describe("native crashes", () => {
  // They skip `before_send`: only modules/crash cleans them, where it is built in.
  it("are caught only where the crash filter is built in", () => {
    const leftOut = (pkg.expo?.autolinking?.apple?.exclude ?? []) as string[];
    expect(autocapture("ios").nativeCrashes).toBe(!leftOut.includes("crash"));
    expect(autocapture("android").nativeCrashes).toBe(true);
  });
});
