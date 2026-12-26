// What the quick sheet over the list and the full New session screen share,
// beside the form itself (src/lib/places.ts).

import { useRouter } from "expo-router";
import { useContext, useEffect } from "react";
import { StyleSheet, TextInput } from "react-native";

import { enterMeans } from "../lib/enter";
import { LinkContext } from "../lib/link";
import { agentName, type SettingSet, type StartForm } from "../lib/places";
import { textStyles, useTheme } from "../theme";
import { Group, Row, useFinePointer } from "../ui";

// What the quick sheet held when More options opened the full form. A route's
// params are strings in its address, and a half-written message has no
// place in one; the page kept it on the history step for the same reason.
let carried: StartForm | null = null;

/** Set before each way to the full form, to nothing when there is nothing to carry. */
export function carryForm(form: StartForm | null): void {
  carried = form;
}

export function carriedForm(): StartForm | null {
  return carried;
}

/**
 * Once the computer says the session asked for began, the link has opened it:
 * `go` shows it. Only while `on`, so one start is followed by one screen.
 */
export function useOnStarted(on: boolean, go: (path: string) => void): void {
  const link = useContext(LinkContext);
  useEffect(() => {
    if (!link || !on) return;
    return link.subscribeEvents((e) => {
      if (e.type === "started") go(`/s/${encodeURIComponent(e.id)}`);
    });
  }, [link, on, go]);
}

/** Opens the started session in place of this screen: Back from it goes where the + was. */
export function useReplaceOnStarted(): void {
  const router = useRouter();
  useOnStarted(true, router.replace);
}

/** One setting the agent offers (model, reasoning), as a list with the current one checked. `bare` when what is around it names it already. */
export function Choices({ set, picked, onPick, bare }: { set: SettingSet; picked?: string; onPick: (key: string, id: string) => void; bare?: boolean }) {
  const current = picked ?? set.current;
  return (
    <Group label={bare ? undefined : set.label}>
      {set.options.map((o) => (
        <Row key={o.id} title={o.name} detail={o.detail} selected={o.id === current} disabled={o.disabled} onPress={() => onPick(set.key, o.id)} />
      ))}
    </Group>
  );
}

interface FirstMessageProps {
  agent: string;
  value: string;
  onChange: (text: string) => void;
  onStart: () => void;
  /** The cursor came or went, for the box around a `bare` one to show. */
  onWriting?: (on: boolean) => void;
  lines: number;
  bare?: boolean;
}

/**
 * The first message of a new session: the one thing every start needs, so it
 * comes first in both forms and has the cursor. `lines` is how tall it starts;
 * `bare` when it sits in a box that is drawn already. Enter starts the session
 * where a mouse points, and adds a line where a finger does.
 */
export function FirstMessage({ agent, value, onChange, onStart, onWriting, lines, bare }: FirstMessageProps) {
  const theme = useTheme();
  const fine = useFinePointer();
  return (
    <TextInput
      accessibilityLabel="First message"
      placeholder={`What should ${agentName(agent)} do?`}
      placeholderTextColor={theme.color.textFaint}
      value={value}
      onChangeText={onChange}
      onKeyPress={(e) => {
        if (!fine || !enterMeans(e.nativeEvent)) return;
        e.preventDefault();
        onStart();
      }}
      onFocus={() => onWriting?.(true)}
      onBlur={() => onWriting?.(false)}
      multiline
      autoFocus
      textAlignVertical="top"
      style={[
        textStyles.body,
        { color: theme.color.text, padding: theme.space.lg, minHeight: theme.size.touch * lines },
        bare ? { outlineWidth: 0 } : [styles.field, { backgroundColor: theme.color.raised, borderColor: theme.color.borderSubtle, borderRadius: theme.radius.lg }],
      ]}
    />
  );
}

const styles = StyleSheet.create({
  field: { borderWidth: StyleSheet.hairlineWidth },
});
