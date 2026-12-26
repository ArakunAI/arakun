// The sheets over a session: the files it changed and each diff (read-only),
// and the model and reasoning it runs with. A port of the phone page's
// components/session/Sheet.tsx; the shortcuts have theirs in Shortcuts.tsx.

import { useEffect, useRef, useState } from "react";
import { ScrollView, StyleSheet, View } from "react-native";

import { ago } from "../../lib/format";
import { useLink } from "../../lib/link";
import type { ClientMessage, Session } from "../../lib/model";
import { useTheme } from "../../theme";
import { Button, Empty, Group, Loading, Row, Sheet, Text } from "../../ui";
import { Counts } from "./Entry";
import { History } from "./History";

/** Which sheet is open. `diffs` are the file's edits in the turn, as [entry, index] pairs; all are shown, in order. */
export type SheetState = { kind: "changes" } | { kind: "diff"; name: string; diffs: [number, number][] } | { kind: "settings" } | null;

export interface Turn {
  text?: string;
  at?: number;
  files: { name: string; path: string; diffs: [number, number][]; added?: number; removed?: number }[];
}

interface Diff {
  path: string;
  new_file?: boolean;
  deleted?: boolean;
  added?: number;
  removed?: number;
  /** A hunk header as a string, else [mark, line number, text]. */
  lines: (string | [string, number | null, string])[];
  cut?: number;
}

interface SettingSet {
  key: string;
  label: string;
  current?: string;
  options: { id: string; name: string; detail?: string; disabled?: boolean }[];
}

export interface SheetsProps {
  sheet: SheetState;
  session: Session;
  send: (m: ClientMessage) => void;
  /** Opens another sheet; null closes. */
  open: (next: SheetState) => void;
}

export function dirOf(path: string): string {
  const i = path.lastIndexOf("/");
  return i < 0 ? "" : path.slice(0, i);
}

/** The sheet open over the session; each asks the computer for what it shows as it comes up. */
export function SessionSheets(props: SheetsProps) {
  const { sheet, session: s, send, open } = props;
  const key = sheet ? (sheet.kind === "diff" ? `diff:${JSON.stringify(sheet.diffs)}` : sheet.kind) : "";
  const asked = useRef("");
  useEffect(() => {
    if (key === asked.current) return;
    asked.current = key;
    if (key === "changes") send({ type: "changes", session: s.id });
    else if (key === "settings") send({ type: "settings", session: s.id });
    else if (key.startsWith("diff:")) for (const [entry, index] of JSON.parse(key.slice(5)) as [number, number][]) send({ type: "diff", session: s.id, entry, index });
  }, [key, s.id, send]);

  // A diff goes back to the list it was picked from.
  const close = () => open(sheet?.kind === "diff" ? { kind: "changes" } : null);
  const title = sheet?.kind === "diff" ? sheet.name : sheet?.kind === "settings" ? "Model and reasoning" : "Changes";
  return (
    <Sheet open={!!sheet} title={title} onClose={close}>
      {sheet?.kind === "changes" ? <ChangesList {...props} /> : null}
      {sheet?.kind === "diff" ? <DiffList diffs={sheet.diffs} onBack={close} /> : null}
      {sheet?.kind === "settings" ? <Settings {...props} /> : null}
    </Sheet>
  );
}

/** What a turn's files are under: its prompt, and when. */
export function turnLabel(t: Turn): string {
  return [t.text || "Prompt", t.at ? ago(t.at) : ""].filter(Boolean).join(" · ");
}

/** The turns that changed files, asked for again when the session changes more; null until they come. Whoever shows them asks first. */
export function useTurns(s: Session, send: (m: ClientMessage) => void): Turn[] | null {
  const turns = useLink((st) => st.changes) as Turn[] | null;
  // The turn just added some: ask for the list again.
  const changes = JSON.stringify(s.changes ?? null);
  const first = useRef(changes);
  useEffect(() => {
    if (changes !== first.current) send({ type: "changes", session: s.id });
    first.current = changes;
  }, [changes, s.id, send]);
  return turns;
}

function ChangesList({ session: s, send, open }: SheetsProps) {
  const theme = useTheme();
  const turns = useTurns(s, send);
  if (!turns) return <Loading what="Reading the changes" />;
  if (!turns.length)
    return (
      <View style={{ gap: theme.space.xl }}>
        <Empty icon="checkmark-circle02" title="No files changed" />
        <History session={s} send={send} />
      </View>
    );
  return (
    <View style={{ gap: theme.space.xl }}>
      <Text variant="callout" tone="textSubtle">
        {s.title || "This session"}
      </Text>
      {turns.map((t, k) => (
        <Group key={k} label={turnLabel(t)}>
          {t.files.map((f, j) => (
            <Row
              key={j}
              title={f.name}
              detail={dirOf(f.path)}
              chevron
              onPress={() => open({ kind: "diff", name: f.name, diffs: f.diffs })}
              trailing={
                <View style={[styles.line, { gap: theme.space.md }]}>
                  {f.diffs.length > 1 ? <Text variant="caption" tone="textFaint">{`${f.diffs.length} edits`}</Text> : null}
                  <Counts added={f.added} removed={f.removed} />
                </View>
              }
            />
          ))}
        </Group>
      ))}
      <History session={s} send={send} />
    </View>
  );
}

function DiffLine({ l }: { l: Diff["lines"][number] }) {
  const theme = useTheme();
  if (typeof l === "string")
    return (
      <Text variant="code" tone="textFaint" style={{ paddingVertical: theme.space.xs }}>
        {l}
      </Text>
    );
  const [mark, num, text] = l;
  const added = mark === "+";
  const removed = mark === "-";
  return (
    <View style={[styles.line, { gap: theme.space.md }, added && { backgroundColor: theme.color.diffAddBg }, removed && { backgroundColor: theme.color.diffDelBg }]}>
      <Text variant="code" tone="textFaint" style={{ minWidth: theme.space.xxxl, textAlign: "right" }}>
        {num ?? ""}
      </Text>
      <Text variant="code" tone={added ? "diffAdd" : removed ? "diffDel" : "textFaint"}>
        {added ? "+" : removed ? "−" : " "}
      </Text>
      <Text variant="code" selectable>
        {text || " "}
      </Text>
    </View>
  );
}

/** A file's edits, in order. `onBack` goes to the list it was picked from; left out where the list is in view. */
export function DiffList({ diffs, onBack }: { diffs: [number, number][]; onBack?: () => void }) {
  const theme = useTheme();
  const got = useLink((st) => st.diffs) as unknown as Record<string, Diff>;
  const n = diffs.length;
  return (
    <View style={{ gap: theme.space.xl }}>
      {onBack ? (
        <View style={[styles.line, styles.between, { gap: theme.space.md }]}>
          <Text variant="caption" tone="textSubtle">
            Read-only · edit on the computer
          </Text>
          <Button label="All changes" icon="arrow-left01" kind="ghost" small onPress={onBack} />
        </View>
      ) : null}
      {diffs.map(([e, i], k) => {
        const d = got[`${e}:${i}`];
        const nth = n > 1 ? `Edit ${k + 1} of ${n}` : "";
        if (!d)
          return (
            <Text key={k} variant="caption" tone="textFaint">
              {[nth, "Loading…"].filter(Boolean).join(" · ")}
            </Text>
          );
        const note = d.new_file ? "New file" : d.deleted ? "Deleted" : "";
        return (
          <View key={k} style={{ gap: theme.space.sm }}>
            <View style={[styles.line, styles.wrap, { gap: theme.space.md }]}>
              {nth ? <Text variant="caption" tone="textSubtle">{nth}</Text> : null}
              {k === 0 ? (
                <Text variant="code" tone="textSubtle">
                  {d.path}
                </Text>
              ) : null}
              {note ? <Text variant="caption" tone="textFaint">{note}</Text> : null}
              <Counts added={d.added} removed={d.removed} />
            </View>
            <ScrollView horizontal style={[styles.box, { backgroundColor: theme.color.sunk, borderColor: theme.color.borderSubtle, borderRadius: theme.radius.md }]}>
              <View style={{ paddingVertical: theme.space.sm, paddingRight: theme.space.lg }}>
                {d.lines.map((l, j) => (
                  <DiffLine key={j} l={l} />
                ))}
              </View>
            </ScrollView>
            {d.cut ? <Text variant="caption" tone="textFaint">{`… ${d.cut} more lines`}</Text> : null}
          </View>
        );
      })}
    </View>
  );
}

// The session's model and reasoning, as it runs; a pick applies from the next message.
function Settings({ session: s, send }: SheetsProps) {
  const theme = useTheme();
  const sets = useLink((st) => st.settings) as SettingSet[] | null;
  // Shown at once; the computer's answer confirms it.
  const [picked, setPicked] = useState<Record<string, string>>({});
  if (!sets) return <Loading what="Reading what the agent offers" />;
  return (
    <View style={{ gap: theme.space.xl }}>
      <Text variant="callout" tone="textSubtle">
        From the next message on
      </Text>
      {!sets.length ? (
        <Text tone="textSubtle">This agent has not said what it offers yet. Try again in a moment.</Text>
      ) : (
        sets.map((set) => {
          const current = picked[set.key] ?? set.current;
          return (
            <Group key={set.key} label={set.label}>
              {set.options.map((o) => (
                <Row
                  key={o.id}
                  title={o.name}
                  detail={o.detail}
                  selected={o.id === current}
                  disabled={o.disabled}
                  onPress={() => {
                    send({ type: "setting", session: s.id, key: set.key, value: o.id });
                    setPicked({ ...picked, [set.key]: o.id });
                  }}
                />
              ))}
            </Group>
          );
        })
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  line: { flexDirection: "row", alignItems: "center" },
  between: { justifyContent: "space-between" },
  wrap: { flexWrap: "wrap" },
  box: { borderWidth: StyleSheet.hairlineWidth },
});
