import { createElement, useId, type ComponentType } from "react";
import { Platform } from "react-native";
import Svg, { Circle, Defs, Ellipse, Mask, Path, Rect } from "react-native-svg";

import { useTheme, type Colors } from "../theme";
import { ICONS, type IconName, type IconNode } from "./icon-data";

export type { IconName };

// The tags tools/mobile-icons.py lets through.
const SHAPES: Record<string, ComponentType<Record<string, unknown>>> = {
  path: Path,
  circle: Circle,
  rect: Rect,
  ellipse: Ellipse,
  defs: Defs,
  mask: Mask,
};

export interface IconProps {
  name: IconName;
  /** Its side in points; 16 when left out. */
  size?: number;
  /** A color from the theme by name; `text` when left out. */
  tone?: keyof Colors;
  /**
   * What it means, for an icon that stands alone. Without it the icon is
   * hidden from screen readers: the words next to it say what it is.
   */
  label?: string;
}

/** One of the brand's line icons, from assets/icons. */
export function Icon({ name, size = 16, tone = "text", label }: IconProps) {
  const theme = useTheme();
  // A mask's id must be one of a kind on the page, which holds many icons.
  const prefix = useId().replace(/[^a-zA-Z0-9]/g, "");
  const icon = ICONS[name];
  const draw = (node: IconNode, key: number): ReturnType<typeof createElement> => {
    const [tag, attrs, kids] = node;
    const props: Record<string, unknown> = { key };
    for (const [k, v] of Object.entries(attrs)) {
      if (k === "id") props.id = `${prefix}${v}`;
      else if (k === "mask") props.mask = v.replace("url(#", `url(#${prefix}`);
      else props[k] = v;
    }
    return createElement(SHAPES[tag], props, ...(kids ?? []).map(draw));
  };
  // The DOM knows neither of these, and React warns for each icon drawn; there aria-hidden says it.
  const native = Platform.OS === "web" ? null : ({ accessible: label != null, importantForAccessibility: label != null ? "yes" : "no-hide-descendants" } as const);
  return (
    <Svg
      width={size}
      height={size}
      viewBox={`0 0 ${icon.box} ${icon.box}`}
      color={theme.color[tone]}
      fill={icon.filled ? "currentColor" : "none"}
      {...native}
      accessibilityRole={label != null ? "image" : undefined}
      accessibilityLabel={label}
      aria-hidden={label == null}
    >
      {icon.body.map(draw)}
    </Svg>
  );
}
