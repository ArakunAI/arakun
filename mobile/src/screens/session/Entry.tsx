// One line of the transcript, as the phone page's Entry.tsx draws it: a
// prompt of yours, the agent's words, a tool call or thought, a plan, a notice.

import { createContext, memo, useContext, type ComponentRef, type ReactNode, type Ref } from "react";
import { Pressable, ScrollView, StyleSheet, View } from "react-native";

import { clock, fmtElapsed } from "../../lib/format";
import { textStyles, useTheme } from "../../theme";
import { subagentOf, type Entry } from "../../lib/model";
import { Icon, Markdown, Spinner, Text, type TableData, type PressState } from "../../ui";
import { SubagentCard, SubagentContext } from "./Subagents";

/**
 * What an entry asks of the screen: pictures, the full-screen views, the
 * changes sheet, a subagent's transcript. Each is optional: without it the
 * entry draws a plain row and offers nothing to open.
 */
export interface EntryHandlers {
  /** Draws a picture of the transcript; through the relay it is fetched apart. */
  renderPic?: (url: string, alt: string) => ReactNode;
  onPic?: (url: string, alt: string) => void;
  onTable?: (table: TableData) => void;
  onDiagram?: (lang: string, code: string) => ReactNode | null;
  /** Opens page `name` of the session's artifacts/ folder over the session. */
  onArtifact?: (name: string) => void;
  /** Opens the transcript of the subagent a tool call started. */
  onSubagent?: (id: string) => void;
  /** Opens the files the session changed. */
  onChanges?: () => void;
}

export const EntryContext = createContext<EntryHandlers>({});

export interface Edits {
  files: number;
  added: number;
  removed: number;
}

const str = (v: unknown) => (typeof v === "string" ? v : "");

// What the agent does between its words: tool calls and thoughts, drawn as
// one branch off the same line.
export const isStep = (e?: Entry) => !!e && (e.type === "tool" || e.type === "thought");

/** The files the turn of prompt `at` changed: its shell edits and what its tools edited. */
export function turnEdits(entries: Entry[], at: number): Edits {
  const prompt = entries[at];
  const files = new Set<string>();
  let added = 0;
  let removed = 0;
  for (const c of (prompt.edits as { path: string; added?: number; removed?: number }[] | undefined) ?? []) {
    files.add(c.path);
    added += c.added || 0;
    removed += c.removed || 0;
  }
  for (let i = at + 1; i < entries.length && entries[i].type !== "user"; i++) {
    const t = entries[i];
    const diffs = t.diffs as { path: string }[] | undefined;
    if (t.type !== "tool" || t.status !== "completed" || !diffs?.length) continue;
    for (const d of diffs) files.add(d.path);
    added += Number(t.added) || 0;
    removed += Number(t.removed) || 0;
  }
  return { files: files.size, added, removed };
}

/** "+3 −2", each part in its color; nothing when both are zero. */
export function Counts({ added, removed }: { added?: number; removed?: number }) {
  if (!added && !removed) return null;
  return (
    <Text variant="caption" accessibilityLabel={[added ? `${added} added` : "", removed ? `${removed} removed` : ""].filter(Boolean).join(", ")}>
      {added ? <Text variant="caption" tone="diffAdd">{`+${added}`}</Text> : null}
      {added && removed ? " " : null}
      {removed ? <Text variant="caption" tone="diffDel">{`−${removed}`}</Text> : null}
    </Text>
  );
}

const filesWord = (n: number) => `${n} file${n === 1 ? "" : "s"}`;

export interface ChangesChipProps {
  edits: Edits;
  label: string;
  /** In the header of a wide window: a button's size, lit while the changes are open next to the session. */
  bar?: boolean;
  open?: boolean;
  ref?: Ref<ComponentRef<typeof View>>;
}

/** "3 files +12 −4": a button to the changes when the screen can open them, else words. */
export function ChangesChip({ edits, label, bar, open: isOpen, ref }: ChangesChipProps) {
  const theme = useTheme();
  const h = useContext(EntryContext);
  const inner = (
    <>
      <Icon name="file-diff" size={12} tone="textSubtle" />
      <Text variant="caption" tone="textSubtle">
        {label}
      </Text>
      <Counts added={edits.added} removed={edits.removed} />
    </>
  );
  const style = [styles.line, { gap: theme.space.xs }];
  if (!h.onChanges) return <View style={style}>{inner}</View>;
  const open = h.onChanges;
  return (
    <Pressable
      ref={ref}
      accessibilityRole="button"
      accessibilityLabel={label.endsWith(" changed") ? label : `${label} changed`}
      accessibilityState={isOpen === undefined ? undefined : { expanded: isOpen }}
      onPress={open}
      hitSlop={bar ? (theme.size.touch - theme.size.toolbar) / 2 : theme.space.md}
      style={({ hovered }: PressState) => [
        style,
        !bar && hovered && styles.hovered,
        bar && [
          styles.bar,
          {
            gap: theme.space.sm,
            minHeight: theme.size.toolbar,
            paddingHorizontal: theme.space.lg,
            borderRadius: theme.radius.md,
            borderColor: theme.color.border,
            backgroundColor: isOpen || hovered ? theme.color.fillSelected : theme.color.raised,
          },
        ],
      ]}
    >
      {inner}
    </Pressable>
  );
}

interface Pic {
  name: string;
  url: string;
}

/** The pictures of an entry: drawn by the screen when it can, else their names. */
function Pics({ images }: { images: Pic[] }) {
  const theme = useTheme();
  const h = useContext(EntryContext);
  if (!images.length) return null;
  return (
    <View style={[styles.wrap, { gap: theme.space.sm }]}>
      {images.map((p, k) =>
        h.renderPic ? (
          <Pressable
            key={k}
            accessibilityRole="imagebutton"
            accessibilityLabel={p.name || "Picture"}
            disabled={!h.onPic}
            onPress={() => h.onPic?.(p.url, p.name)}
            style={styles.full}
          >
            {h.renderPic(p.url, p.name)}
          </Pressable>
        ) : (
          <View key={k} style={[styles.line, { gap: theme.space.xs }]}>
            <Icon name="image01" size={12} tone="textSubtle" />
            <Text variant="caption" tone="textSubtle">
              {p.name}
            </Text>
          </View>
        ),
      )}
    </View>
  );
}

/** Which of an entry's folds are open, by their order in it, and how to open or close one. */
export interface Folds {
  open?: Record<number, boolean>;
  onFold: (k: number, open: boolean) => void;
}

/** A row that opens to show more: a tool call, a thought, pasted text. */
function Fold({ k, folds, label, head, children, first = false }: { k: number; folds: Folds; label: string; head: ReactNode; children: ReactNode; first?: boolean }) {
  const theme = useTheme();
  const open = folds.open?.[k] ?? first;
  return (
    <View>
      <Pressable
        accessibilityRole="button"
        accessibilityLabel={label}
        accessibilityState={{ expanded: open }}
        onPress={() => folds.onFold(k, !open)}
        style={({ pressed, hovered }: PressState) => [styles.line, { minHeight: theme.size.toolbar, gap: theme.space.md }, (pressed || hovered) && styles.hovered]}
      >
        {head}
      </Pressable>
      {open ? <View style={{ gap: theme.space.sm, paddingBottom: theme.space.sm }}>{children}</View> : null}
    </View>
  );
}

/** Output or pasted text, in the code face, scrolling sideways rather than wrapping. */
function Output({ text }: { text: string }) {
  const theme = useTheme();
  return (
    <ScrollView horizontal style={{ backgroundColor: theme.color.sunk, borderRadius: theme.radius.md }} contentContainerStyle={{ padding: theme.space.md }}>
      <Text variant="code" tone="textMuted" selectable>
        {text}
      </Text>
    </ScrollView>
  );
}

function UserEntry({ e, edits, folds, onHold }: { e: Entry; edits: Edits | null; folds: Folds; onHold?: (text: string) => void }) {
  const theme = useTheme();
  const text = str(e.text);
  const meta: string[] = [];
  if (e.at) meta.push(clock(Number(e.at)));
  if (e.elapsed_ms) meta.push(`Worked for ${fmtElapsed(Number(e.elapsed_ms))}`);
  const pastes = (e.pastes as { lines: number; text: string }[] | undefined) ?? [];
  const hold = text && onHold ? () => onHold(text) : undefined;
  return (
    <View style={[styles.mine, { gap: theme.space.xs }]}>
      <Pressable
        // Holding a message of yours offers to keep it as a shortcut.
        onLongPress={hold}
        accessibilityActions={hold ? [{ name: "longpress", label: "Keep as shortcut" }] : undefined}
        onAccessibilityAction={(ev) => ev.nativeEvent.actionName === "longpress" && hold?.()}
        style={[
          styles.bubble,
          { backgroundColor: theme.color.fillSelected, borderRadius: theme.radius.xl, paddingVertical: theme.space.md, paddingHorizontal: theme.space.lg, gap: theme.space.sm },
        ]}
      >
        {text ? <Text selectable>{text}</Text> : null}
        <Pics images={(e.images as Pic[] | undefined) ?? []} />
        {pastes.map((p, k) => (
          <Fold
            key={k}
            k={k}
            folds={folds}
            label={`Pasted text, ${p.lines} line${p.lines === 1 ? "" : "s"}`}
            head={
              <Text variant="callout" tone="textSubtle">
                {`Pasted text · ${p.lines} line${p.lines === 1 ? "" : "s"}`}
              </Text>
            }
          >
            <Output text={p.text} />
          </Fold>
        ))}
      </Pressable>
      {meta.length || edits?.files ? (
        <View style={[styles.line, { gap: theme.space.md }]}>
          {meta.length ? (
            <Text variant="caption" tone="textFaint">
              {meta.join(" · ")}
            </Text>
          ) : null}
          {edits?.files ? <ChangesChip edits={edits} label={filesWord(edits.files)} /> : null}
        </View>
      ) : null}
    </View>
  );
}

/** Done, failed or under way, at the end of a step's row. */
function StepState({ status }: { status: string }) {
  if (status === "failed") return <Icon name="mark-cross" size={14} tone="error" />;
  if (status === "completed") return <Icon name="tick02" size={14} tone="textFaint" />;
  return <Spinner />;
}

/** A tool call's row, open when it failed; the pictures it returned show with the row closed. */
function ToolEntry({ e, folds }: { e: Entry; folds: Folds }) {
  const theme = useTheme();
  const h = useContext(EntryContext);
  const status = str(e.status);
  const command = str(e.command);
  const title = command ? `Ran ${command}` : str(e.title);
  const added = Number(e.added) || 0;
  const removed = Number(e.removed) || 0;
  const diffs = (e.diffs as { path: string; added: number; removed: number }[] | undefined) ?? [];
  const locations = (e.locations as string[] | undefined) ?? [];
  const output = str(e.output) + (e.exit_code != null && e.exit_code !== 0 ? `\n[exit ${String(e.exit_code)}]` : "");
  // A page the agent wrote for the Artifacts tab, by its file name there.
  const artifact = typeof e.artifact === "string" && e.artifact ? e.artifact : null;
  const said = status === "failed" ? "failed" : status === "completed" ? "done" : "running";
  const head = (
    <>
      <Text variant="callout" tone="textMuted" numberOfLines={1} style={styles.grow}>
        {command ? (
          <>
            {"Ran "}
            <Text variant="code" tone="text">
              {command}
            </Text>
          </>
        ) : (
          title
        )}
      </Text>
      <Counts added={added} removed={removed} />
      <StepState status={status} />
    </>
  );
  return (
    <View style={{ gap: theme.space.xs }}>
      <Fold k={0} folds={folds} label={`${title}, ${said}`} head={head} first={status === "failed"}>
        {diffs.map((d, k) => (
          <View key={k} style={[styles.line, { gap: theme.space.md }]}>
            <Text variant="code">{String(d.path).split(/[\\/]/).pop()}</Text>
            <Counts added={d.added} removed={d.removed} />
          </View>
        ))}
        {locations.map((f, k) => (
          <Text key={k} variant="code" tone="textSubtle">
            {f}
          </Text>
        ))}
        {output ? <Output text={output} /> : null}
      </Fold>
      {artifact && h.onArtifact ? (
        <Pressable
          accessibilityRole="button"
          accessibilityLabel={`Open artifact ${artifact}`}
          onPress={() => h.onArtifact?.(artifact)}
          style={[styles.line, { gap: theme.space.sm, minHeight: theme.size.toolbar }]}
        >
          <Icon name="arrow-expand01" size={14} tone="link" />
          <Text variant="callout" tone="link">
            Open artifact
          </Text>
        </Pressable>
      ) : null}
      <Pics images={(e.images as Pic[] | undefined) ?? []} />
    </View>
  );
}

function ThoughtEntry({ e, folds }: { e: Entry; folds: Folds }) {
  const head = (
    <>
      <Text variant="callout" tone="textMuted" style={styles.grow}>
        Thought
      </Text>
      <StepState status="completed" />
    </>
  );
  return (
    <Fold k={0} folds={folds} label="Thought" head={head}>
      <Text variant="callout" tone="textSubtle" selectable>
        {str(e.text)}
      </Text>
    </Fold>
  );
}

/** A Task or Agent call whose subagent the computer listed is its card; any other call stays a row. */
function ToolOrSubagent({ e, folds }: { e: Entry; folds: Folds }) {
  const sub = useContext(SubagentContext);
  const h = useContext(EntryContext);
  const a = sub ? subagentOf(e, sub.subagents) : undefined;
  return a ? <SubagentCard a={a} onSubagent={h.onSubagent} /> : <ToolEntry e={e} folds={folds} />;
}

function PlanEntry({ e }: { e: Entry }) {
  const theme = useTheme();
  const items = (e.entries as { status: string; content: string }[] | undefined) ?? [];
  return (
    <View accessibilityRole="list" style={{ gap: theme.space.sm }}>
      {items.map((p, k) => {
        const done = p.status === "completed";
        const now = p.status === "in_progress";
        return (
          <View key={k} accessibilityRole="none" accessibilityLabel={`${p.content}, ${done ? "done" : now ? "under way" : "to do"}`} accessible style={[styles.top, { gap: theme.space.md }]}>
            <View style={[styles.box, { height: textStyles.body.lineHeight }]}>
              <Icon name={done ? "checkmark-circle02" : now ? "circle-dot" : "circle"} size={14} tone={done ? "success" : now ? "link" : "textFaint"} />
            </View>
            <Text tone={done ? "textSubtle" : "text"} style={styles.grow}>
              {p.content}
            </Text>
          </View>
        );
      })}
    </View>
  );
}

export interface EntryRowProps {
  e: Entry;
  /** Who is talking, over what comes first after your words: the agent's name; "" for none. */
  who: string;
  /** A step that follows another, drawn on the same line. */
  step: boolean;
  edits: Edits | null;
  folds: Folds;
  onHold?: (text: string) => void;
}

function Body({ e, edits, folds, onHold }: Omit<EntryRowProps, "who" | "step">) {
  const h = useContext(EntryContext);
  switch (e.type) {
    case "user":
      return <UserEntry e={e} edits={edits} folds={folds} onHold={onHold} />;
    case "agent":
      return <Markdown src={str(e.text)} renderPic={h.renderPic} onPic={h.onPic} onTable={h.onTable} onDiagram={h.onDiagram} />;
    case "thought":
      return <ThoughtEntry e={e} folds={folds} />;
    case "tool":
      return <ToolOrSubagent e={e} folds={folds} />;
    case "plan":
      return <PlanEntry e={e} />;
    case "notice":
      return (
        <Text variant="callout" tone={e.error ? "error" : "textFaint"}>
          {str(e.text)}
        </Text>
      );
    case "compacted":
      return (
        <Text variant="callout" tone="textFaint">
          {`Context compacted${e.before != null && e.after != null ? ` · ${String(e.before)}% → ${String(e.after)}%` : ""}`}
        </Text>
      );
    default:
      return (
        <Text variant="callout" tone="textFaint">
          {String(e.type)}
        </Text>
      );
  }
}

function Row({ e, who, step, edits, folds, onHold }: EntryRowProps) {
  const theme = useTheme();
  return (
    <View
      style={[
        { paddingHorizontal: theme.space.xl, paddingTop: step ? 0 : theme.space.lg },
        // Steps hang off one line on the left.
        isStep(e) && { marginLeft: theme.space.xl, paddingLeft: theme.space.lg, borderLeftWidth: StyleSheet.hairlineWidth, borderLeftColor: theme.color.border },
      ]}
    >
      {who ? (
        <Text variant="eyebrow" style={{ marginBottom: theme.space.xs }}>
          {who}
        </Text>
      ) : null}
      <Body e={e} edits={edits} folds={folds} onHold={onHold} />
    </View>
  );
}

/** One entry; drawn again only when the entry, its edits or its folds change. */
export const EntryRow = memo(
  Row,
  (a, b) =>
    a.e === b.e &&
    a.who === b.who &&
    a.step === b.step &&
    a.folds.open === b.folds.open &&
    a.onHold === b.onHold &&
    a.edits?.files === b.edits?.files &&
    a.edits?.added === b.edits?.added &&
    a.edits?.removed === b.edits?.removed,
);

const styles = StyleSheet.create({
  hovered: { opacity: 0.7 },
  bar: { borderWidth: StyleSheet.hairlineWidth },
  line: { flexDirection: "row", alignItems: "center" },
  top: { flexDirection: "row", alignItems: "flex-start" },
  wrap: { flexDirection: "row", flexWrap: "wrap" },
  grow: { flex: 1, minWidth: 0 },
  box: { justifyContent: "center" },
  mine: { alignItems: "flex-end" },
  bubble: { maxWidth: "88%" },
  full: { width: "100%" },
});
