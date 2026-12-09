// The surface of what floats over the content: buttons, the account
// button, the +, sheets and toasts. Liquid Glass on iOS (Glass.ios.tsx);
// here, on Android and the web, which have no such material, it is the
// theme's fill.
import { View, type ViewProps } from "react-native";

export interface GlassProps extends ViewProps {
  /** The color where there is no glass. */
  fill: string;
  /** Tints the glass, for the one main action. */
  tint?: string;
  /** Answers a touch: for a control, not a panel. */
  interactive?: boolean;
}

/** Whether `Glass` is glass here and now; a solid surface draws its own edge only when not. */
export function useLiquidGlass(): boolean {
  return false;
}

export function Glass({ fill, tint: _tint, interactive: _interactive, style, ...rest }: GlassProps) {
  return <View style={[{ backgroundColor: fill }, style]} {...rest} />;
}
