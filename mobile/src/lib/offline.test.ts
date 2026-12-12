// What the offline banner says while a cloud environment wakes, or would not.
import { offlineLine } from "./offline";

describe("the offline banner", () => {
  it("says a cloud environment asked to wake is waking", () => {
    expect(offlineLine({ pcOffline: 5, host: "cloud-otter", waking: true, wakeRefused: "" }, null)).toBe("Waking cloud-otter…");
    expect(offlineLine({ pcOffline: 5, host: "", waking: true }, null)).toBe("Waking the cloud environment…");
  });

  it("says why a wake was refused, in the service's words", () => {
    const said = "This month's 20 cloud hours are used up.";
    expect(offlineLine({ pcOffline: 5, host: "cloud-otter", waking: false, wakeRefused: said }, null)).toBe(said);
  });

  it("is empty with nothing to say", () => {
    expect(offlineLine({ pcOffline: null, host: "mbp" }, null)).toBe("");
  });
});
