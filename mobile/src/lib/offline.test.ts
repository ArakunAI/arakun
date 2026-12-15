import { offlineLine } from "./offline";

describe("the offline line", () => {
  it("says a cloud environment wakes, or why it will not, before how long it has been away", () => {
    const away = { pcOffline: 1_700_000_000, host: "cloud-1" };
    expect(offlineLine({ ...away, waking: true }, null)).toBe("Waking cloud-1…");
    expect(offlineLine({ ...away, waking: false, wakeRefused: "This month's hours are used." }, null)).toBe("This month's hours are used.");
    expect(offlineLine(away, null)).toMatch(/^Arakun on cloud-1 is away since /);
  });
});
