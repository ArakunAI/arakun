// The phone page's old addresses, from bookmarks, home-screen apps and notices,
// land on the screen they named.
import { pathOfOldAddress } from "./addresses";

describe("an old page address", () => {
  it("opens the session it named, in both of the page's forms", () => {
    expect(pathOfOldAddress("#/s/abc")).toBe("/s/abc");
    expect(pathOfOldAddress("#s=abc")).toBe("/s/abc");
    expect(pathOfOldAddress("#/s/abc?sheet=changes")).toBe("/s/abc?sheet=changes");
  });

  it("opens the screens that kept their name", () => {
    for (const p of ["/signin", "/computers", "/new", "/usage", "/settings", "/pair"]) expect(pathOfOldAddress(`#${p}`)).toBe(p);
  });

  it("opens the list for the list and the screens that are part of the start now", () => {
    for (const p of ["/", "/inbox", "/sessions", "/moved", "/offline", "/fatal", "/nope"]) expect(pathOfOldAddress(`#${p}`)).toBe("/");
  });

  it("leaves an address that is not one of the page's", () => {
    expect(pathOfOldAddress("")).toBeNull();
    expect(pathOfOldAddress("#top")).toBeNull();
  });
});
