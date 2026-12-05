import { useEffect, useMemo, useState, type ReactNode } from "react";
import { Pressable, View } from "react-native";
import Svg, { Circle, G, Path, Polyline, Rect } from "react-native-svg";

import { tokens, useTheme } from "../../theme";
import { useReduceMotion } from "../motion";
import { BOX, CX, FLOOR, FULL, PROP_ROOM, SMALL } from "./art";
import { MascotSim, type Frame, type Mood, type Prop } from "./sim";

export type { Mood };

// What a screen reader hears for each mood, in the words of docs/design.md
// "Status" and GLOSSARY.md.
const WORD: Record<Mood, string> = {
  idle: "Idle",
  thinking: "Thinking",
  working: "Working",
  waiting: "Waiting on you",
  done: "Done",
  error: "Failed",
  sleeping: "Asleep",
};

const seconds = () => Date.now() / 1000;

export interface MascotProps {
  mood?: Mood;
  /** Its width in points; 96 when left out. Under 48 it draws the simpler head and no symbols. */
  size?: number;
  /** Leave room above the head for the mood's symbol; true when left out. */
  symbols?: boolean;
  /**
   * Hidden from screen readers, and no hop, where it only decorates (an
   * empty state). Otherwise it is an image named "Arakun" with its mood.
   */
  decorative?: boolean;
}

/**
 * Arakun's raccoon, alive: the brand drawing on springs, with eyes that blink
 * and look around, and one pose and one symbol per mood. A tap makes it hop.
 * With Reduce Motion it holds still in the mood's pose.
 */
export function Mascot({ mood = "idle", size = 96, symbols = true, decorative }: MascotProps) {
  const theme = useTheme();
  const still = useReduceMotion();
  const [sim] = useState(() => new MascotSim(mood, seconds()));
  const [moving, setMoving] = useState<Frame>(() => sim.step(mood, seconds(), false));
  // Held still, it draws once per mood and nothing runs between.
  const held = useMemo(() => (still ? sim.step(mood, seconds(), true) : null), [sim, mood, still]);
  const frame = held ?? moving;

  useEffect(() => {
    if (still) return;
    let id = requestAnimationFrame(function tick() {
      setMoving(sim.step(mood, seconds(), false));
      id = requestAnimationFrame(tick);
    });
    return () => cancelAnimationFrame(id);
  }, [sim, mood, still]);

  const small = size < 48;
  const art = small ? SMALL : FULL;
  const top = symbols && !small ? PROP_ROOM : 0;
  const height = (size * (BOX.h + top)) / BOX.w;
  const [hx, hy, rot, sx, sy] = frame.head;
  const eye = tokens.dark.accent;
  const propColor = frame.prop === "ask" ? theme.color.accentInk : theme.dark ? theme.brand.paper : theme.brand.ink;
  const bigger = small ? 1.3 : 1;

  const drawing = (
    <Svg width={size} height={height} viewBox={`${BOX.x} ${BOX.y - top} ${BOX.w} ${BOX.h + top}`}>
      {/* Squash and turn about the chin. */}
      <G transform={`translate(${CX + hx} ${FLOOR + hy}) rotate(${rot}) scale(${sx} ${sy}) translate(${-CX} ${-FLOOR})`}>
        {/* The ink parts alone, then the head with them as holes, as the
            desktop paints it: nothing shows behind the head on any ground. */}
        <Path d={art.ink} fill={theme.brand.ink} />
        <Path d={art.body} fill={theme.brand.paper} fillRule="evenodd" />
        {art.eyes.map((r, i) => {
          const mirror = i === 0 ? 1 : -1;
          const w = r.w * frame.eye[0] * bigger;
          const h = r.h * Math.max(0.06, frame.eye[1]) * frame.blink * bigger;
          const at = `translate(${r.cx + frame.look[0] * 4.5} ${r.cy + frame.look[1] * 4}) rotate(${frame.eye[2] * mirror})`;
          return (
            <G key={i} transform={at}>
              {frame.eyes === "open" ? (
                <Rect x={-w / 2} y={-h / 2} width={w} height={h} rx={Math.min(w, h) / 2} fill={eye} />
              ) : frame.eyes === "happy" ? (
                <Path d={`M${-w * 0.75} 4Q0 -10 ${w * 0.75} 4`} stroke={eye} strokeWidth={5.5} strokeLinecap="round" fill="none" />
              ) : (
                <Path d="M-7 -7L7 7M7 -7L-7 7" stroke={eye} strokeWidth={5.5} strokeLinecap="round" fill="none" />
              )}
            </G>
          );
        })}
      </G>
      {top > 0 && frame.prop && frame.propAlpha > 0.02 ? (
        <G
          opacity={frame.propAlpha}
          transform={`translate(${CX + hx * 0.5} ${-19.3 + hy * 0.6}) scale(${0.6 + 0.4 * frame.propAlpha})`}
        >
          {symbol(frame.prop, frame.t, propColor)}
        </G>
      ) : null}
    </Svg>
  );

  if (decorative) {
    return (
      <View accessible={false} importantForAccessibility="no-hide-descendants" accessibilityElementsHidden>
        {drawing}
      </View>
    );
  }
  return (
    <Pressable accessibilityRole="image" accessibilityLabel={`Arakun, ${WORD[mood]}`} onPress={() => sim.tap(seconds())}>
      {drawing}
    </Pressable>
  );
}

/** The symbol over the head, `t` seconds into the mood. */
function symbol(prop: Prop, t: number, color: string): ReactNode {
  const line = { stroke: color, strokeLinecap: "round" as const, strokeLinejoin: "round" as const, fill: "none" };
  switch (prop) {
    case "dots":
      return [0, 1, 2].map((i) => {
        const u = Math.max(0, Math.sin(t * 5.2 - i * 0.95));
        return <Circle key={i} cx={-21 + 21 * i} cy={-9 * u} r={7} fill={color} opacity={0.4 + 0.6 * u} />;
      });
    case "ask": {
      const hook = Array.from({ length: 15 }, (_, k) => {
        const u = -Math.PI + (k / 14) * 1.3 * Math.PI;
        return `${9 * Math.cos(u)},${-9 + 9 * Math.sin(u)}`;
      });
      return (
        <G transform={`translate(0 ${-7 * Math.abs(Math.sin(t * Math.PI))}) rotate(${6 * Math.sin(t * 3.1)})`}>
          <Polyline points={[...hook, "0,3"].join(" ")} strokeWidth={7} {...line} />
          <Circle cx={0} cy={13} r={4.5} fill={color} />
        </G>
      );
    }
    case "bang":
      return (
        <G transform={`translate(${t < 0.8 ? 5 * Math.sin(t * 42) * Math.exp(-3 * t) : 0} 0)`}>
          <Path d="M0 -18L0 1" strokeWidth={8} {...line} />
          <Circle cx={0} cy={12} r={4.5} fill={color} />
        </G>
      );
    case "check": {
      // Drawn on in 0.3 s: the tick's length, dashed and moved along.
      const length = Math.hypot(10, 11) + Math.hypot(21, 23);
      const drawn = Math.min(1, t / 0.3);
      return (
        <Polyline
          points="-15,0 -5,11 16,-12"
          strokeWidth={9}
          strokeDasharray={[length, length]}
          strokeDashoffset={length * (1 - drawn)}
          {...line}
        />
      );
    }
    case "zzz":
      // Three z's drifting up and fading, one after the other.
      return [0, 1, 2].map((i) => {
        const u = (t * 0.45 + i / 3) % 1;
        const s = (8 + 8 * u) / 2;
        return (
          <Polyline
            key={i}
            points={`${-s},${-s} ${s},${-s} ${-s},${s} ${s},${s}`}
            transform={`translate(${4 + 48 * u} ${12 - 40 * u})`}
            opacity={Math.sin(u * Math.PI)}
            strokeWidth={4}
            {...line}
          />
        );
      });
  }
}
