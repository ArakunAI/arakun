// The bottom of the session: the queued prompts, the stop row while the
// agent works, the shortcuts or what `/` and `@` complete, and the box. A
// phone's return key writes a new line: a prompt often has several, and a
// half-written one sent by accident sets the agent to work. Only the button
// sends there. In a browser with a mouse Enter sends, as on the desktop.

import { useEffect, useMemo, useRef, useState, type ComponentRef, type ReactNode } from "react";
import { Image, Keyboard, Platform, Pressable, ScrollView, StyleSheet, TextInput, View, type TextInputInstance, type TextInputKeyPressEvent } from "react-native";

import { accept, complete, wants, type Command, type Completion } from "../../lib/complete";
import { BLANK, cutSends, type Cut } from "../../lib/drafts";
import type { Session } from "../../lib/model";
import { enterMeans, type KeyPress } from "../../lib/enter";
import { agentName } from "../../lib/places";
import type { Shot } from "../../lib/shots";
import { textStyles, useTheme } from "../../theme";
import { Button, IconButton, Text, useFinePointer, type PressState } from "../../ui";
import { useSide } from "../pane";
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
  /** Pictures are held over the session: the box shows where they go. */
  dropping?: boolean;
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
  dropping,
}: ComposerProps) {
  const theme = useTheme();
  const side = useSide();
  const fine = useFinePointer();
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
  // The row the arrow keys are on, for this word: the next one starts at the top.
  const [moved, setMoved] = useState<{ word: string | null; to: number }>({ word: null, to: 0 });
  const active = moved.word === word ? moved.to : 0;

  const change = (text: string) => {
    setDraft(text);
    setMoved({ word: null, to: 0 });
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
    // Sending puts the keyboard away so the reply has the screen. With a real
    // one the next message goes in the same box.
    if (fine) box.current?.focus();
    else Keyboard.dismiss();
  };

  /** What a key does before the box gets it; false leaves it to the box. */
  const onKey = (e: TextInputKeyPressEvent["nativeEvent"] & KeyPress): boolean => {
    const enter = enterMeans(e);
    const plain = !e.shiftKey && !e.altKey && !e.ctrlKey && !e.metaKey && !e.isComposing;
    const rows = completion?.items.length ?? 0;
    if (completion && plain) {
      if (e.key === "Escape") {
        setDismissed(word);
        return true;
      }
      const by = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
      if (by && rows) {
        setMoved({ word, to: (active + by + rows) % rows });
        return true;
      }
      // A name written out in full has nothing left to complete: Enter sends it.
      const written = completion.items[active]?.insert.trim() === draft.slice(completion.start, completion.end);
      if (rows && (e.key === "Tab" || (enter && !written))) {
        pick(completion, active);
        return true;
      }
    }
    if (!enter) return false;
    if (enter === "now" && s.status === "working") onSubmit({ now: true });
    else if (hasDraft) send();
    return true;
  };

  const waiting = s.status !== "working" && !hasDraft;
  // A message sent while the agent works waits for its turn to end.
  const hint = s.status === "working" ? "Queue a follow-up" : `Message ${s.agent ? agentName(s.agent) : "the agent"}`;
  const add = <IconButton icon="image-add01" label="Add photos" disabled={shots.length >= MOST_SHOTS} onPress={onAddShots} />;
  // The arrow alone: a word here took a quarter of the box from the message.
  const arrow = <IconButton primary icon="arrow-up02" label="Send" disabled={!hasDraft} onPress={send} />;
  return (
    <View>
      <Queue session={s} onTakeBack={onTakeBack} onResume={onResumeQueue} />
      <StopRow session={s} hasDraft={hasDraft} onStop={() => (hasDraft ? onSubmit({ now: true }) : onCancel())} />
      {completion ? (
        <Completions completion={completion} active={active} onPick={(i) => pick(completion, i)} onDismiss={() => setDismissed(word)} />
      ) : writing || waiting ? (
        <CutsRow writing={writing} onUse={pickCut} onMore={onOpenCuts} />
      ) : null}
      {shots.length ? <ShotChips shots={shots} onRemove={onRemoveShot} /> : null}
      <View
        style={[
          styles.bar,
          side ? null : [styles.line, Platform.OS === "web" ? styles.fixed : styles.grows],
          {
            gap: side ? 0 : theme.space.md,
            marginHorizontal: theme.space.lg,
            marginBottom: theme.space.md,
            padding: theme.space.sm,
            paddingLeft: side ? theme.space.sm : theme.space.lg,
            borderRadius: theme.radius.xl,
            borderColor: dropping || (writing && Platform.OS === "web") ? theme.color.accent : theme.color.border,
            backgroundColor: theme.color.raised,
          },
        ]}
      >
        {side ? null : add}
        <TextInput
          ref={box}
          accessibilityLabel={hint}
          placeholder={hint}
          placeholderTextColor={theme.color.textFaint}
          value={draft}
          onChangeText={change}
          onKeyPress={(e) => {
            if (fine && onKey(e.nativeEvent)) e.preventDefault();
          }}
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
            side ? { paddingHorizontal: theme.space.md } : styles.grow,
            // The box around it shows the focus.
            { outlineWidth: 0, color: theme.color.text, maxHeight: textStyles.body.lineHeight * MAX_LINES + theme.space.md * 2, paddingVertical: theme.space.md },
          ]}
        />
        {/* With room, the message has the whole width and the buttons a row under it. */}
        {side ? (
          <View style={[styles.line, { gap: theme.space.md }]}>
            {add}
            <View style={styles.grow} />
            <EnterHint>{s.status === "working" ? "Enter queues" : "Enter sends"}</EnterHint>
            {arrow}
          </View>
        ) : (
          arrow
        )}
      </View>
    </View>
  );
}

/** What Enter does, next to the button that does the same; nothing where a finger types. */
export function EnterHint({ children }: { children: ReactNode }) {
  return useFinePointer() ? (
    <Text variant="caption" tone="textFaint">
      {children}
    </Text>
  ) : null;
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

interface CompletionsProps {
  completion: Completion;
  /** The row Enter picks. */
  active: number;
  onPick: (i: number) => void;
  onDismiss: () => void;
}

/** What `/` or `@` completes, over the box. A tap puts it in the draft. */
function Completions({ completion: c, active, onPick, onDismiss }: CompletionsProps) {
  const theme = useTheme();
  const list = useRef<ComponentRef<typeof ScrollView>>(null);
  // The arrow keys keep their row in view, with the ones before it.
  useEffect(() => {
    list.current?.scrollTo({ y: Math.max(0, active - 3) * theme.size.touch, animated: false });
  }, [active, theme.size.touch]);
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
        <ScrollView ref={list} role="menu" accessibilityLabel={name} keyboardShouldPersistTaps="always" style={{ maxHeight: theme.size.touch * 5 }}>
          {c.items.map((item, i) => (
            <Pressable
              key={item.label}
              role="menuitem"
              accessibilityState={{ selected: i === active }}
              accessibilityLabel={item.detail ? `${item.label}, ${item.detail}` : item.label}
              onPress={() => onPick(i)}
              style={({ pressed, hovered }: PressState) => [
                styles.item,
                { minHeight: theme.size.touch, paddingHorizontal: theme.space.lg, gap: theme.space.md },
                (pressed || hovered || i === active) && { backgroundColor: theme.color.fillHover },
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
  bar: { borderWidth: StyleSheet.hairlineWidth },
  // The buttons stay at the bottom as the message grows to several lines.
  grows: { alignItems: "flex-end" },
  // The page's box is two rows from the start and does not grow: the buttons sit level with its middle.
  fixed: { alignItems: "center" },
  item: { flexDirection: "row", alignItems: "center" },
  line: { flexDirection: "row", alignItems: "center" },
  grow: { flex: 1, minWidth: 0 },
});
