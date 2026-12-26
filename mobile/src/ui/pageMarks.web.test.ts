/**
 * @jest-environment ./src/lib/page-environment.js
 */
import { wordless } from "./pageMarks.web";

describe("the button whose name shows under the mouse", () => {
  const at = (html: string) => {
    document.body.innerHTML = html;
    return wordless(document.querySelector("[data-at]"))?.name;
  };

  it("is one with only an icon, from anywhere inside it", () => {
    expect(at('<div role="button" aria-label="Mute"><svg data-at></svg></div>')).toBe("Mute");
    expect(at('<button data-at aria-label="Send"></button>')).toBe("Send");
  });

  it("is not one that has words, nor what is no button", () => {
    expect(at('<button aria-label="Start a session"><span data-at>Start</span></button>')).toBeUndefined();
    expect(at('<div aria-label="Chart" data-at></div>')).toBeUndefined();
  });
});
