// The bottom of the session: the queued prompts, the stop row while the
// agent works, the shortcuts or what `/` and `@` complete, and the box. The
// keyboard's return key writes a new line: a prompt often has several, and a
// half-written one sent by accident sets the agent to work. Only the button
// sends.

import { useEffect, useMemo, useRef, useState } from "react";
import { Image, Keyboard, Platform, Pressable, ScrollView, StyleSheet, TextInput, View, type TextInputInstance } from "react-native";

import { accept, complete, wants, type Command, type Completion } from "../../lib/complete";
import { BLANK, cutSends, type Cut } from "../../lib/drafts";
import type { Session } from "../../lib/model";
import { agentName } from "../../lib/places";
import type { Shot } from "../../lib/shots";
import { textStyles, useTheme } from "../../theme";
import { Button, IconButton, Text } from "../../ui";
import { MOST_SHOTS } from "./pickShots";
import { Queue } from "./Queue";
import { CutsRow, usedCut } from "./Shortcuts";
import { StopRow } from "./StopRow";

// The box grows with what is written, up to a few lines.
const MAX_LINES = 6;

export interface ComposerProps {
  session: Session;
  draft: string;
  setDraft: (text: string) => void;
  /** Sends what is written, or `text` instead; `now` stops a running turn for it. */
  onSubmit: (opts: { now?: boolean; text?: string }) => void;
  /** Stop tapped twice, with nothing written. */
  onCancel: () => void;
  /** Queued prompt `index` tapped to take back. */
  onTakeBack: (index: number, text: string) => void;
  onResumeQueue: () => void;
  onOpenCuts: () => void;
  /** The session's slash commands, for `/`. */
  commands: Command[];
  /** Its project's files, for `@`; null until the computer sent them. */
  files: string[] | null;
  /** The computer sent only part of the files. */
  filesCut: boolean;
  /** `@` was typed and there are no files yet: ask the computer. */
  onNeedFiles: () => void;
  /** The photos to send with the message. */
  shots: Shot[];
  onAddShots: () => void;
  onRemoveShot: (index: number) => void;
}

export function Composer({
  session: s,
  draft,
  setDraft,
  onSubmit,
  onCancel,
  onTakeBack,
  onResumeQueue,
  onOpenCuts,
  commands,
  files,
  filesCut,
  onNeedFiles,
  shots,
  onAddShots,
  onRemoveShot,
}: ComposerProps) {
  const theme = useTheme();
  const box = useRef<TextInputInstance>(null);
  const [writing, setWriting] = useState(false);
  const [numeric, setNumeric] = useState(false);
  const hasDraft = draft.trim().length > 0 || shots.length > 0;
  // Where the caret is, for the word it completes; null while the box is not focused.
  const [caret, setCaret] = useState<number | null>(null);
  // A list taken away stays away until the word changes.
  const [dismissed, setDismissed] = useState<string | null>(null);
  const word = caret === null ? null : `${caret}:${draft}`;
  const wanted = caret === null ? null : wants(draft, caret);
  const asking = wanted?.kind === "file" && files === null;
  useEffect(() => {
    if (asking) onNeedFiles();
  }, [asking, onNeedFiles]);
  const completion = useMemo<Completion | null>(
    () => (caret === null || word === dismissed ? null : complete(draft, caret, commands, files, filesCut)),
    [caret, draft, commands, files, filesCut, word, dismissed],
  );

  const change = (text: string) => {
    setDraft(text);
    // Typing puts the caret after what was typed; the selection event that
    // follows on a device corrects it when it is elsewhere.
    setCaret(text.length);
  };

  const pick = (c: Completion, i: number) => {
    const item = c.items[i];
    if (!item) return;
    const next = accept(draft, c, item);
    setDraft(next.text);
    setCaret(next.caret);
    box.current?.focus();
    box.current?.setSelection?.(next.caret, next.caret);
  };

  const pickCut = (picked: Cut) => {
    const c = usedCut(picked.id);
    if (!c) return;
    if (cutSends(c)) return onSubmit({ text: c.text });
    const at = c.text.indexOf(BLANK);
    const before = draft && !/\s$/.test(draft) ? `${draft} ` : draft;
    const value = before + c.text.replace(BLANK, "");
    // A blank takes a number: the number pad comes up for it.
    setNumeric(at >= 0);
    setDraft(value);
    const pos = at >= 0 ? before.length + at : value.length;
    setCaret(pos);
    box.current?.focus();
    box.current?.setSelection?.(pos, pos);
  };

  const send = () => {
    onSubmit({});
    setNumeric(false);
    // Sending puts the keyboard away so the reply has the screen.
    Keyboard.dismiss();
  };

  const waiting = s.status !== "working" && !hasDraft;
  // A message sent while the agent works waits for its turn to end.
  const hint = s.status === "working" ? "Queue a follow-up" : `Message ${s.agent ? agentName(s.agent) : "the agent"}`;
  return (
    <View>
      <Queue session={s} onTakeBack={onTakeBack} onResume={onResumeQueue} />
      <StopRow session={s} hasDraft={hasDraft} onStop={() => (hasDraft ? onSubmit({ now: true }) : onCancel())} />
      {completion ? (
        <Completions completion={completion} onPick={(i) => pick(completion, i)} onDismiss={() => setDismissed(word)} />
      ) : writing || waiting ? (
        <CutsRow writing={writing} onUse={pickCut} onMore={onOpenCuts} />
      ) : null}
      {shots.length ? <ShotChips shots={shots} onRemove={onRemoveShot} /> : null}
      <View
        style={[
          styles.bar,
          Platform.OS === "web" ? styles.fixed : styles.grows,
          {
            gap: theme.space.md,
            marginHorizontal: theme.space.lg,
            marginBottom: theme.space.md,
            padding: theme.space.sm,
            paddingLeft: theme.space.lg,
            borderRadius: theme.radius.xl,
            borderColor: theme.color.border,
            backgroundColor: theme.color.raised,
          },
        ]}
      >
        <IconButton icon="image-add01" label="Add photos" disabled={shots.length >= MOST_SHOTS} onPress={onAddShots} />
        <TextInput
          ref={box}
          accessibilityLabel={hint}
          placeholder={hint}
          placeholderTextColor={theme.color.textFaint}
          value={draft}
          onChangeText={change}
          onSelectionChange={(ev) => {
            const { start, end } = ev.nativeEvent.selection;
            setCaret(start === end ? start : null);
          }}
          onFocus={() => setWriting(true)}
          onBlur={() => {
            setWriting(false);
            setCaret(null);
          }}
          multiline
          inputMode={numeric ? "numeric" : "text"}
          textAlignVertical="top"
          style={[
            textStyles.body,
            styles.grow,
            { color: theme.color.text, maxHeight: textStyles.body.lineHeight * MAX_LINES + theme.space.md * 2, paddingVertical: theme.space.md },
          ]}
        />
        {/* The arrow alone: a word here took a quarter of the box from the message. */}
        <IconButton primary icon="arrow-up02" label="Send" disabled={!hasDraft} onPress={send} />
      </View>
    </View>
  );
}

/** The photos going with the message, each with a way to take it out. */
export function ShotChips({ shots, onRemove }: { shots: Shot[]; onRemove: (index: number) => void }) {
  const theme = useTheme();
  return (
    <ScrollView horizontal contentContainerStyle={{ gap: theme.space.sm, paddingHorizontal: theme.space.lg, paddingBottom: theme.space.sm }}>
      {shots.map((sh, i) => (
        <View key={`${sh.name}-${i}`} style={[styles.line, { gap: theme.space.xs }]}>
          <Image
            source={{ uri: sh.thumb }}
            accessibilityLabel={sh.name}
            style={{ width: theme.size.touch, height: theme.size.touch, borderRadius: theme.radius.md, backgroundColor: theme.color.fillRaised }}
          />
          <IconButton icon="cancel01" label={`Remove ${sh.name}`} onPress={() => onRemove(i)} />
        </View>
      ))}
    </ScrollView>
  );
}

/** What `/` or `@` completes, over the box. A tap puts it in the draft. */
function Completions({ completion: c, onPick, onDismiss }: { completion: Completion; onPick: (i: number) => void; onDismiss: () => void }) {
  const theme = useTheme();
  const name = c.kind === "command" ? "Commands" : "Files";
  return (
    <View
      style={{
        marginHorizontal: theme.space.lg,
        marginBottom: theme.space.sm,
        borderRadius: theme.radius.lg,
        borderWidth: StyleSheet.hairlineWidth,
        borderColor: theme.color.border,
        backgroundColor: theme.color.raised,
        overflow: "hidden",
      }}
    >
      <View style={[styles.item, { paddingLeft: theme.space.lg, gap: theme.space.md }]}>
        <Text variant="eyebrow" style={styles.grow}>
          {name}
        </Text>
        <Button label="Hide" accessibilityLabel={`Hide ${name.toLowerCase()}`} small kind="ghost" onPress={onDismiss} />
      </View>
      {c.cut ? (
        <Text variant="caption" tone="textSubtle" style={{ paddingHorizontal: theme.space.lg, paddingBottom: theme.space.sm }}>
          {c.items.length ? "Some files are not listed. Type more of the name." : "No match among the files listed. Type the path."}
        </Text>
      ) : null}
      {c.items.length ? (
        // A tap on the list must not take the keyboard down.
        <ScrollView role="menu" accessibilityLabel={name} keyboardShouldPersistTaps="always" style={{ maxHeight: theme.size.touch * 5 }}>
          {c.items.map((item, i) => (
            <Pressable
              key={item.label}
              role="menuitem"
              accessibilityLabel={item.detail ? `${item.label}, ${item.detail}` : item.label}
              onPress={() => onPick(i)}
              style={({ pressed }) => [
                styles.item,
                { minHeight: theme.size.touch, paddingHorizontal: theme.space.lg, gap: theme.space.md },
                (pressed || i === 0) && { backgroundColor: theme.color.fillHover },
              ]}
            >
              <Text variant="code" numberOfLines={1}>
                {item.label}
              </Text>
              {item.detail ? (
                <Text variant="caption" tone="textSubtle" numberOfLines={1} style={styles.grow}>
                  {item.detail}
                </Text>
              ) : null}
            </Pressable>
          ))}
        </ScrollView>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  bar: { flexDirection: "row", borderWidth: StyleSheet.hairlineWidth },
  // The buttons stay at the bottom as the message grows to several lines.
  grows: { alignItems: "flex-end" },
  // The page's box is two rows from the start and does not grow: the buttons sit level with its middle.
  fixed: { alignItems: "center" },
  item: { flexDirection: "row", alignItems: "center" },
  line: { flexDirection: "row", alignItems: "center" },
  grow: { flex: 1, minWidth: 0 },
});
