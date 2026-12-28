// A browser reads only aria-*: react-native-web leaves out accessibilityState.
// The switch drawn inside is hidden, so the row has to say how it stands.
import type { ReactElement } from "react";

import { SwitchRow, Toggle } from "./List";

jest.mock("react-native", () => jest.requireActual("react-native-web"));
jest.mock("./Status", () => ({ StatusMark: () => null }));
jest.mock("./Icon", () => ({ Icon: () => null }));

// No types: react-dom is here for the web export only.
const { renderToStaticMarkup } = jest.requireActual<{ renderToStaticMarkup: (el: ReactElement) => string }>("react-dom/server");

/** The first switch in the page's HTML, the row's own. */
const row = (el: ReactElement) => /<[^>]*role="switch"[^>]*>/.exec(renderToStaticMarkup(el))?.[0] ?? "";

it.each([true, false])("says on the web whether a switch is on: %s", (on) => {
  const nothing = () => {};
  expect(row(<Toggle title="Turn finished" on={on} onChange={nothing} />)).toContain(`aria-checked="${on}"`);
  expect(row(<SwitchRow title="Nightly tests" onPress={nothing} on={on} onChange={nothing} />)).toContain(`aria-checked="${on}"`);
});
