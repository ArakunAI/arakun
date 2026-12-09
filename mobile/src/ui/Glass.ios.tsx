// Liquid Glass, the material iOS 26 draws its controls and sheets in. Only
// iOS has it (expo-glass-effect is a UIKit view), so Glass.tsx is the other
// platforms' file. An older iOS, a build without it, or Reduce Transparency
// gets the solid surface, as everywhere else.
import { GlassView, isLiquidGlassAvailable } from "expo-glass-effect";
import { useEffect, useState } from "react";
import { AccessibilityInfo, View } from "react-native";

import { useTheme } from "../theme";
import type { GlassProps } from "./Glass";

export type { GlassProps } from "./Glass";

export function useLiquidGlass(): boolean {
  const [reduced, setReduced] = useState(false);
  useEffect(() => {
    let live = true;
    void AccessibilityInfo.isReduceTransparencyEnabled().then((on) => live && setReduced(on));
    const sub = AccessibilityInfo.addEventListener("reduceTransparencyChanged", setReduced);
    return () => {
      live = false;
      sub.remove();
    };
  }, []);
  return !reduced && isLiquidGlassAvailable();
}

export function Glass({ fill, tint, interactive, style, ...rest }: GlassProps) {
  const theme = useTheme();
  const glass = useLiquidGlass();
  if (!glass) return <View style={[{ backgroundColor: fill }, style]} {...rest} />;
  return (
    <GlassView
      glassEffectStyle="regular"
      // The app's own scheme, which follows the system's: the glass matches the screen under it.
      colorScheme={theme.dark ? "dark" : "light"}
      tintColor={tint}
      isInteractive={interactive}
      style={style}
      {...rest}
    />
  );
}
