/**
 * @jest-environment ./src/lib/page-environment.js
 */
import { renderHook } from "@testing-library/react-native";
import type { RefObject } from "react";
import type { TextInputInstance } from "react-native";

import { moveFocus, useSearchKey } from "./keys.web";

const key = (init: object) => {
  const e = Object.assign(new Event("keydown", { bubbles: true, cancelable: true }), { shiftKey: false, altKey: false, ctrlKey: false, metaKey: false }, init);
  document.dispatchEvent(e);
  return e;
};

describe("the search shortcut", () => {
  afterEach(() => {
    document.body.innerHTML = "";
  });

  it("puts the cursor in the box, except under an open sheet", async () => {
    const focus = jest.fn();
    await renderHook(() => useSearchKey({ current: { focus } } as unknown as RefObject<TextInputInstance>));
    key({ key: "k" });
    expect(focus).not.toHaveBeenCalled();
    // One of the two, by the system the test runs on.
    const pressed = [key({ key: "k", ctrlKey: true }), key({ key: "k", metaKey: true })];
    expect(focus).toHaveBeenCalledTimes(1);
    expect(pressed.filter((e) => e.defaultPrevented)).toHaveLength(1);
    document.body.innerHTML = '<div aria-modal="true"></div>';
    key({ key: "k", ctrlKey: true });
    key({ key: "k", metaKey: true });
    expect(focus).toHaveBeenCalledTimes(1);
  });
});

describe("the arrow keys in a list", () => {
  it("start at the first row and stop at the ends", () => {
    document.body.innerHTML = '<input/><div id="list"><div role="button" tabindex="0">a</div><button>b</button></div>';
    const list = document.getElementById("list");
    expect(moveFocus(list, 1)).toBe(true);
    expect(document.activeElement?.textContent).toBe("a");
    expect(moveFocus(list, 1)).toBe(true);
    expect(document.activeElement?.textContent).toBe("b");
    expect(moveFocus(list, 1)).toBe(false);
    expect(moveFocus(list, -1)).toBe(true);
    expect(document.activeElement?.textContent).toBe("a");
    expect(moveFocus(null, 1)).toBe(false);
  });
});
