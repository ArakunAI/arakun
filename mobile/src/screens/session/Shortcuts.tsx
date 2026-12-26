// Shortcuts: phrases kept on this phone, to send without typing them again.
// One either fills the box (shown while writing) or sends at once (shown
// while the agent waits). The order is the user's own: a finger learns where
// each one sits. A port of the phone page's Shortcuts.tsx.

import { useState } from "react";
import { Pressable, ScrollView, StyleSheet, Switch, TextInput, View } from "react-native";

import { BLANK, CUT_SHORT, cutName, cutSends, loadCuts, storeCuts, type Cut } from "../../lib/drafts";
import { HERE } from "../../lib/here";
import { textStyles, useTheme } from "../../theme";
import { Button, Group, Icon, IconButton, Row, Sheet, Text, toast, type PressState } from "../../ui";

/** A rounded chip over the box. */
function Chip({ label, go, onPress, children }: { label: string; go?: boolean; onPress: () => void; children?: React.ReactNode }) {
  const theme = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      onPress={onPress}
      style={({ pressed, hovered }: PressState) => [
        styles.chip,
        {
          gap: theme.space.xs,
          minHeight: theme.size.toolbar,
          paddingHorizontal: theme.space.lg,
          borderRadius: theme.radius.xl,
          borderColor: go ? theme.color.accent : theme.color.border,
          backgroundColor: pressed ? theme.color.fillHover : hovered ? theme.color.fillSelected : theme.color.raised,
        },
      ]}
    >
      {children ?? (
        <Text variant="buttonSmall" tone={go ? "accentInk" : "text"} numberOfLines={1}>
          {label}
        </Text>
      )}
    </Pressable>
  );
}

/** The row of shortcuts over the composer. `writing`: the box has the focus. */
export function CutsRow({ writing, onUse, onMore }: { writing: boolean; onUse: (c: Cut) => void; onMore: () => void }) {
  const theme = useTheme();
  const shown = loadCuts().filter((c) => cutSends(c) === !writing);
  return (
    <ScrollView
      horizontal
      showsHorizontalScrollIndicator={false}
      // A tap on the row must not take the keyboard down.
      keyboardShouldPersistTaps="always"
      contentContainerStyle={{ gap: theme.space.sm, paddingHorizontal: theme.space.xl, paddingVertical: theme.space.xs }}
    >
      {shown.map((c) => (
        <Chip key={c.id} label={c.name || cutName(c.text)} go={!writing} onPress={() => onUse(c)} />
      ))}
      <Chip label="Shortcuts" onPress={onMore}>
        <Icon name="add01" size={14} />
        {shown.length ? null : <Text variant="buttonSmall">Shortcuts</Text>}
      </Chip>
    </ScrollView>
  );
}

/** Counts a use; the shortcut as kept, or null when it is gone. */
export function usedCut(id: string): Cut | null {
  const cuts = loadCuts();
  const c = cuts.find((x) => x.id === id);
  if (!c) return null;
  c.n = (c.n || 0) + 1;
  storeCuts(cuts);
  return c;
}

/** What a shortcut starts from: one being changed, or a text to keep. */
export type CutSeed = Partial<Cut> & { text: string };

/** Which shortcut sheet is open over the session. */
export type CutsOpen = { kind: "cuts" } | { kind: "cut"; seed: CutSeed; fromList: boolean } | null;

/** The shortcut sheets: every shortcut in its two groups, or the form for one. */
export function CutsSheets({ open, setOpen }: { open: CutsOpen; setOpen: (next: CutsOpen) => void }) {
  const close = () => setOpen(null);
  if (open?.kind === "cut") {
    const done = () => setOpen(open.fromList ? { kind: "cuts" } : null);
    return (
      <Sheet open title={open.seed.id ? "Shortcut" : "New shortcut"} onClose={done}>
        <CutForm seed={open.seed} fromList={open.fromList} onDone={done} />
      </Sheet>
    );
  }
  return (
    <Sheet open={open?.kind === "cuts"} title="Shortcuts" onClose={close}>
      <CutList onEdit={(c) => setOpen({ kind: "cut", seed: c, fromList: true })} onNew={() => setOpen({ kind: "cut", seed: { text: "" }, fromList: true })} />
    </Sheet>
  );
}

function CutList({ onEdit, onNew }: { onEdit: (c: Cut) => void; onNew: () => void }) {
  const theme = useTheme();
  const [cuts, setCuts] = useState(loadCuts);
  const up = (c: Cut) => {
    const all = loadCuts();
    const i = all.findIndex((x) => x.id === c.id);
    if (i < 0) return;
    // Up within its own group: the one before it that sends the same way.
    let j = i - 1;
    while (j >= 0 && cutSends(all[j]) !== cutSends(all[i])) j--;
    if (j < 0) return;
    [all[i], all[j]] = [all[j], all[i]];
    if (storeCuts(all)) setCuts(all);
  };
  const group = (label: string, items: Cut[]) =>
    items.length ? (
      <Group label={label}>
        {items.map((c, i) => (
          <Row
            key={c.id}
            title={c.name || cutName(c.text)}
            detail={c.text}
            onPress={() => onEdit(c)}
            trailing={
              <View style={[styles.line, { gap: theme.space.md }]}>
                <Text variant="caption" tone="textFaint">{`${c.n || 0}×`}</Text>
                <IconButton icon="arrow-up01" label={`Move up: ${c.name || cutName(c.text)}`} disabled={!i} onPress={() => up(c)} />
              </View>
            }
          />
        ))}
      </Group>
    ) : null;
  return (
    <View style={{ gap: theme.space.lg }}>
      <Text variant="callout" tone="textSubtle">
        {`Kept ${HERE}`}
      </Text>
      {cuts.length ? (
        <>
          {group("When you write · fills the box", cuts.filter((c) => !cutSends(c)))}
          {group("When the agent waits · sends right away", cuts.filter(cutSends))}
          <Text variant="caption" tone="textFaint">
            Press one to change it. The arrow moves it up its row of buttons.
          </Text>
        </>
      ) : (
        <Text variant="callout" tone="textFaint">
          No shortcuts yet. Hold a message you sent to keep it, or press New shortcut to write one.
        </Text>
      )}
      <Button label="New shortcut" icon="add01" kind="outline" onPress={onNew} />
    </View>
  );
}

/** The form for a new shortcut, or for the one being changed. `onDone` leaves it, saved or not. */
function CutForm({ seed, fromList, onDone }: { seed: CutSeed; fromList: boolean; onDone: () => void }) {
  const theme = useTheme();
  const [named, setNamed] = useState(!!seed.id);
  const [c, setC] = useState(() => ({
    id: seed.id || null,
    n: seed.n || 0,
    name: seed.name || cutName(seed.text),
    text: seed.text,
    send: seed.id ? !!seed.send : seed.text.length > 0 && seed.text.length <= CUT_SHORT,
  }));
  const blank = c.text.includes(BLANK);
  const digits = /\d+/.test(c.text);
  const sends = c.send && !blank;
  const where = blank
    ? "Off: it has a blank to fill first. It shows above the keyboard and fills the box."
    : sends
      ? "On: one press sends it. It shows when the agent is waiting for you."
      : "Off: it shows above the keyboard and fills the box, so you can change it first.";
  // Until the name is typed by hand it follows the text.
  const setText = (text: string) => setC({ ...c, text, name: named ? c.name : cutName(text) });
  const save = () => {
    const body = c.text.trim();
    if (!body) return toast("Write what it sends first");
    const all = loadCuts();
    const keep: Cut = { id: c.id || `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`, name: c.name.trim() || cutName(body), text: body, send: !!c.send, n: c.n };
    const i = all.findIndex((x) => x.id === keep.id);
    if (i >= 0) all[i] = keep;
    else all.push(keep);
    if (!storeCuts(all)) return;
    if (!fromList) toast("Shortcut saved");
    onDone();
  };
  const field = [
    textStyles.body,
    {
      color: theme.color.text,
      backgroundColor: theme.color.raised,
      borderColor: theme.color.borderSubtle,
      borderRadius: theme.radius.lg,
      borderWidth: StyleSheet.hairlineWidth,
      padding: theme.space.lg,
    },
  ];
  return (
    <View style={{ gap: theme.space.md }}>
      <Text variant="eyebrow">Name on the button</Text>
      <TextInput
        accessibilityLabel="Name on the button"
        maxLength={28}
        autoComplete="off"
        value={c.name}
        onChangeText={(name) => {
          setNamed(true);
          setC({ ...c, name });
        }}
        style={field}
      />
      <Text variant="eyebrow">What it sends</Text>
      <TextInput accessibilityLabel="What it sends" multiline value={c.text} onChangeText={setText} textAlignVertical="top" style={[field, { minHeight: theme.size.touch * 2 }]} />
      {blank ? (
        <Text variant="caption" tone="textSubtle">
          {`${BLANK} is a blank: you type the number each time.`}
        </Text>
      ) : null}
      {!blank && digits ? <Button label="Make the number a blank" small kind="outline" onPress={() => setText(c.text.replace(/\d+/, BLANK))} /> : null}
      <View style={[styles.line, { gap: theme.space.lg }]}>
        <View style={[styles.grow, { gap: theme.space.xxs }]}>
          <Text variant="bodyStrong">Send right away</Text>
          <Text variant="caption" tone="textSubtle">
            {where}
          </Text>
        </View>
        <Switch
          accessibilityLabel="Send right away"
          value={sends}
          disabled={blank}
          onValueChange={(send) => setC({ ...c, send })}
          trackColor={{ true: theme.color.accent, false: theme.color.fillSelected }}
        />
      </View>
      <View style={[styles.line, styles.end, { gap: theme.space.md }]}>
        {c.id ? <Button label="Delete" kind="danger" onPress={() => storeCuts(loadCuts().filter((x) => x.id !== c.id)) && onDone()} /> : null}
        <Button label="Save shortcut" onPress={save} />
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  chip: { flexDirection: "row", alignItems: "center", borderWidth: StyleSheet.hairlineWidth },
  line: { flexDirection: "row", alignItems: "center" },
  end: { justifyContent: "flex-end" },
  grow: { flex: 1, minWidth: 0 },
});
