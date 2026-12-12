import { useFonts } from "expo-font";

import { fontName } from "../theme";

// Geist from the repository's assets/fonts, which the desktop and the other
// apps read too: Metro bundles the files at build time (metro.config.js).
const FONTS = {
  [fontName("sans", "400")]: require("../../../assets/fonts/Geist-Regular.ttf"),
  [fontName("sans", "500")]: require("../../../assets/fonts/Geist-Medium.ttf"),
  [fontName("sans", "600")]: require("../../../assets/fonts/Geist-SemiBold.ttf"),
  [fontName("mono", "400")]: require("../../../assets/fonts/GeistMono-Regular.ttf"),
  [fontName("mono", "500")]: require("../../../assets/fonts/GeistMono-Medium.ttf"),
};

/** True once Geist is loaded, or failed to load and the system font stands in. */
export function useKitFonts(): boolean {
  const [loaded, error] = useFonts(FONTS);
  return loaded || error != null;
}
