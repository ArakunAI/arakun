import { Text as RNText, type TextProps as RNTextProps } from "react-native";

import { textStyles, useTheme, type Colors, type TextVariant } from "../theme";

export interface TextProps extends RNTextProps {
  /** Which text style; `body` when left out. */
  variant?: TextVariant;
  /** A color from the theme by name; `text`, or `textFaint` for an eyebrow. */
  tone?: keyof Colors;
}

/** Words on screen, in one of the theme's text styles. It scales with the system text size. */
export function Text({ variant = "body", tone, style, children, ...rest }: TextProps) {
  const theme = useTheme();
  const eyebrow = variant === "eyebrow";
  const color = theme.color[tone ?? (eyebrow ? "textFaint" : "text")];
  return (
    <RNText
      {...rest}
      style={[textStyles[variant], { color }, eyebrow && { textTransform: "uppercase", letterSpacing: theme.space.xxs / 2 }, style]}
    >
      {children}
    </RNText>
  );
}
