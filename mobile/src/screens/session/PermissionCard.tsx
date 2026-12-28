// What the agent wants to do, with what it would touch, and the answers: allow
// once and deny side by side, and "always" apart, since it lasts the session.
// The card folds, to read the log under it first. A port of the phone page's
// components/session/PermissionCard.tsx.

import { useState } from "react";
import { Pressable, StyleSheet, View } from "react-native";

import { askedLine, type AutomationAsked } from "../../lib/automations";
import type { Entry } from "../../lib/model";
import { useTheme } from "../../theme";
import { Button, Card, HoldButton, Text, type PressState } from "../../ui";
import { useSide } from "../pane";
import { AskHead } from "./AskHead";
import { AutomationAsk } from "./AutomationAsk";
import { useArmed } from "./armed";

// Wide enough to see the fill run, where the button is not as wide as the card.
const HOLD_WIDTH = 200;

export interface PermissionOption {
  id: string;
  name: string;
  /** allow_once, allow_always, reject_once… */
  kind: string;
}

export interface Permission {
  tool_call_id: string;
  title: string;
  options: PermissionOption[];
  /** Set when it asks to add, change or remove an automation; `title` then says all of it as text. */
  automation?: AutomationAsked | null;
}

/** What it asks in one line. */
export const permissionLine = (p: Permission) => (p.automation ? askedLine(p.automation) : p.title);

function AlwaysButton({ option, onAnswer }: { option: PermissionOption; onAnswer: (id: string) => void }) {
  const theme = useTheme();
  const [armed, tap] = useArmed(3000);
  const side = useSide();
  const title = armed ? "Press again to always allow" : option.name;
  const sub = "For the rest of this session · press twice";
  // Next to the other answers, where a wide window has room for it.
  if (side)
    return (
      <Button
        kind="ghost"
        small
        label={armed ? title : `${title} · this session`}
        accessibilityLabel={armed ? title : `${title}, for the rest of this session, press twice`}
        onPress={() => tap() && onAnswer(option.id)}
      />
    );
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={title}
      accessibilityHint={sub}
      onPress={() => tap() && onAnswer(option.id)}
      style={({ pressed, hovered }: PressState) => [
        styles.line,
        {
          gap: theme.space.lg,
          minHeight: theme.size.touch,
          paddingHorizontal: theme.space.lg,
          paddingVertical: theme.space.md,
          borderRadius: theme.radius.md,
          borderWidth: StyleSheet.hairlineWidth,
          borderColor: armed ? theme.color.attention : theme.color.border,
          backgroundColor: pressed ? theme.color.fillHover : hovered ? theme.color.fillSelected : theme.color.raised,
        },
      ]}
    >
      <Text variant="bodyStrong" tone="attention">
        !
      </Text>
      <View style={[styles.grow, { gap: theme.space.xxs }]}>
        <Text variant="bodyStrong" tone={armed ? "attention" : "text"}>
          {title}
        </Text>
        <Text variant="caption" tone="textSubtle">
          {sub}
        </Text>
      </View>
    </Pressable>
  );
}

export interface PermissionCardProps {
  permission: Permission;
  onAnswer: (optionId: string) => void;
  /** Where the session runs, said under the command. */
  place?: string;
  /** The tool call that asks, for its kind and the files it would touch. */
  tool?: Entry;
}

export function PermissionCard({ permission: p, onAnswer, place, tool }: PermissionCardProps) {
  const theme = useTheme();
  const side = useSide();
  const [folded, setFolded] = useState(false);
  const kind = tool?.kind ? String(tool.kind) : "";
  const diffs = (tool?.diffs as { path: string }[] | undefined) ?? [];
  const files = diffs.map((d) => String(d.path).split(/[\\/]/).pop());
  const where = [place, ...files.slice(0, 3)].filter(Boolean).join(" · ");
  const always = p.options.filter((o) => o.kind === "allow_always");
  // Deny first, then Allow: the thumb rests on the right.
  const main = p.options.filter((o) => o.kind !== "allow_always").reverse();
  const lasting = always.map((o) => <AlwaysButton key={o.id} option={o} onAnswer={onAnswer} />);
  return (
    <Card tone="needsYou">
      <AskHead label="Asks permission" tag={kind} peek={permissionLine(p)} folded={folded} onFold={() => setFolded(!folded)} />
      {folded ? null : (
        <View style={{ gap: theme.space.md, paddingTop: theme.space.xs }}>
          {p.automation ? (
            <AutomationAsk asked={p.automation} />
          ) : (
            <View style={{ backgroundColor: theme.color.sunk, borderRadius: theme.radius.md, padding: theme.space.md }}>
              <Text variant="code" selectable numberOfLines={6}>
                {p.title}
              </Text>
            </View>
          )}
          {where && !p.automation ? (
            <Text variant="caption" tone="textSubtle" numberOfLines={1}>
              {where}
            </Text>
          ) : null}
          <View style={[styles.line, side && styles.wrap, { gap: theme.space.md }]}>
            {main.map((o) =>
              o.kind.startsWith("allow") ? (
                <View key={o.id} style={[styles.line, side ? { minWidth: HOLD_WIDTH } : styles.fill]}>
                  <HoldButton verb={o.name.toLowerCase()} onDone={() => onAnswer(o.id)} />
                </View>
              ) : (
                <Button key={o.id} kind="outline" label={o.name} onPress={() => onAnswer(o.id)} />
              ),
            )}
            {side ? lasting : null}
          </View>
          {side ? null : lasting}
        </View>
      )}
    </Card>
  );
}

const styles = StyleSheet.create({
  line: { flexDirection: "row", alignItems: "center" },
  grow: { flex: 1, minWidth: 0 },
  fill: { flexGrow: 1 },
  wrap: { flexWrap: "wrap" },
});
