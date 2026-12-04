import { useColorScheme } from "react-native";

import * as tokens from "./tokens";

export { tokens };

export type Colors = { [K in keyof typeof tokens.dark]: string };

export interface Theme {
  dark: boolean;
  color: Colors;
  type: typeof tokens.type;
  space: typeof tokens.space;
  radius: typeof tokens.radius;
  size: typeof tokens.size;
}

/** The theme for the system's setting. Dark unless it asks for light, as on the phone page. */
export function themeFor(scheme: string | null | undefined): Theme {
  const dark = scheme !== "light";
  return {
    dark,
    color: dark ? tokens.dark : tokens.light,
    type: tokens.type,
    space: tokens.space,
    radius: tokens.radius,
    size: tokens.size,
  };
}

export function useTheme(): Theme {
  return themeFor(useColorScheme());
}
