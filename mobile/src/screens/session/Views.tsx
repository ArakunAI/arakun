// What opens over the session: a picture full size, a table, a drawing or an
// artifact full screen. And the pictures themselves, which are fetched apart
// through the link. A port of the phone page's components/session/Views.tsx.

import { useEffect, useState, useSyncExternalStore } from "react";
import { Image, Platform, Pressable, ScrollView, StyleSheet, View } from "react-native";

import { api } from "../../lib/api";
import type { ArtifactPage } from "../../lib/model";
import { useTheme } from "../../theme";
import { Icon, Loading, Overlay, Text, type TableData, type PressState } from "../../ui";
import { drawing, drawingPage, type Drawing } from "./diagrams";
import { HtmlFrame } from "./HtmlFrame";

// Pictures stand on their own, no taller than this, as on the phone page.
const PIC_MAX = 360;

function base64(bytes: Uint8Array): string {
  let chars = "";
  // In pieces: one call with every byte would pass too many arguments.
  for (let i = 0; i < bytes.length; i += 0x8000) chars += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(chars);
}

/**
 * The relay serves no images: the computer sends them inside the channel.
 * The computer's own `/…` links are fetched apart, once at a time each, and
 * shown as data addresses; everything else (data:, http) loads as written.
 * On the web on the computer's own server they load as written too, as on
 * the phone page; an app has no server of its own to load them from.
 */
export class PicStore {
  private got = new Map<string, string>();
  private flying = new Map<string, Promise<string | undefined>>();
  private listeners = new Set<() => void>();

  constructor(private relay: boolean) {}

  private fetched(url: string): boolean {
    return (this.relay || Platform.OS !== "web") && url.startsWith("/");
  }

  /** The address to show `url` from now; undefined while it is fetched. */
  get = (url: string): string | undefined => (this.fetched(url) ? this.got.get(url) : url);

  subscribe = (fn: () => void): (() => void) => {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  };

  /** Fetches `url` unless it is here or on its way. A failure is tried again on the next call. */
  load = (url: string): Promise<string | undefined> => {
    if (!this.fetched(url)) return Promise.resolve(url);
    const got = this.got.get(url);
    if (got) return Promise.resolve(got);
    const flying = this.flying.get(url);
    if (flying) return flying;
    const p = api(url)
      .then(async (res) => {
        if (!res.ok) return undefined;
        const type = res.headers?.get("Content-Type") || "image/png";
        const src = `data:${type};base64,${base64(new Uint8Array(await res.arrayBuffer()))}`;
        this.got.set(url, src);
        for (const fn of this.listeners) fn();
        return src;
      })
      // The link went away, or the computer with it; the picture stays blank.
      .catch(() => undefined)
      .finally(() => this.flying.delete(url));
    this.flying.set(url, p);
    return p;
  };
}

/** The screen's pictures, which go with it. */
export function usePics(relay: boolean): PicStore {
  const [store] = useState(() => new PicStore(relay));
  return store;
}

/**
 * A picture of the transcript. It follows the store itself, so a picture
 * that arrives draws this picture only, not the entry around it. Whoever
 * places it makes it a button.
 */
export function Pic({ store, url, alt }: { store: PicStore; url: string; alt: string }) {
  const theme = useTheme();
  const src = useSyncExternalStore(store.subscribe, () => store.get(url));
  const [ratio, setRatio] = useState(4 / 3);
  useEffect(() => {
    if (!src) void store.load(url);
  }, [store, url, src]);
  const box = { width: "100%" as const, aspectRatio: ratio, maxHeight: PIC_MAX, borderRadius: theme.radius.lg };
  if (!src) return <View testID="pic-waiting" style={[box, { backgroundColor: theme.color.fillRaised }]} />;
  return (
    <Image
      source={{ uri: src }}
      alt={alt}
      accessibilityIgnoresInvertColors
      onLoad={(e) => {
        const { width, height } = e.nativeEvent.source;
        if (width && height) setRatio(width / height);
      }}
      resizeMode="contain"
      style={box}
    />
  );
}

/** A picture over everything. */
export function PicView({ src, alt, onClose }: { src: string; alt: string; onClose: () => void }) {
  const theme = useTheme();
  return (
    <Overlay open title={alt || "Picture"} onClose={onClose}>
      <Pressable accessibilityRole="button" accessibilityLabel="Close the picture" onPress={onClose} style={[styles.grow, { padding: theme.space.md }]}>
        <Image source={{ uri: src }} alt={alt} accessibilityIgnoresInvertColors resizeMode="contain" style={styles.grow} />
      </Pressable>
    </Overlay>
  );
}

/** A table full screen: every row and column, scrolling both ways. */
export function TableView({ table, onClose }: { table: TableData; onClose: () => void }) {
  const theme = useTheme();
  const width = theme.space.xxxl * 5;
  const line = { borderBottomWidth: StyleSheet.hairlineWidth, borderBottomColor: theme.color.borderSubtle };
  const row = (cells: string[], head: boolean, key: number) => (
    <View key={key} style={[styles.line, line, head && { backgroundColor: theme.color.sheet }]}>
      {table.head.map((_, j) => (
        <View key={j} style={{ width, paddingVertical: theme.space.md, paddingHorizontal: theme.space.lg }}>
          <Text variant={head ? "caption" : "body"} tone={head ? "textSubtle" : "text"} selectable>
            {cells[j] ?? ""}
          </Text>
        </View>
      ))}
    </View>
  );
  const n = table.rows.length;
  return (
    <Overlay open title="Table" detail={`${n} row${n === 1 ? "" : "s"} · ${table.head.length} columns`} onClose={onClose}>
      <ScrollView horizontal>
        <ScrollView contentContainerStyle={{ paddingBottom: theme.space.xxl }}>
          {row(table.head, true, -1)}
          {table.rows.map((r, i) => row(r, false, i))}
        </ScrollView>
      </ScrollView>
    </Overlay>
  );
}

/** A drawing full screen, wide enough for a flowchart. */
export function DrawingView({ d, onClose }: { d: Drawing; onClose: () => void }) {
  const theme = useTheme();
  const html = drawingPage(d, theme, true);
  return (
    <Overlay open title={d.title} detail={d.caption} onClose={onClose}>
      {Platform.OS === "web" ? (
        <ScrollView horizontal contentContainerStyle={{ padding: theme.space.lg }}>
          <HtmlFrame html={html} title={d.title} kind="drawing" />
        </ScrollView>
      ) : (
        <HtmlFrame html={html} title={d.title} kind="drawing" style={styles.grow} />
      )}
    </Overlay>
  );
}

/** A fenced block drawn as a chart or flowchart, with its code a tap away and Open; null to leave it as code. */
export function drawDiagram(lang: string, code: string, onOpen: (d: Drawing) => void) {
  const d = drawing(lang, code);
  return d ? <DiagramCard d={d} code={code} onOpen={onOpen} /> : null;
}

function DiagramCard({ d, code, onOpen }: { d: Drawing; code: string; onOpen: (d: Drawing) => void }) {
  const theme = useTheme();
  const [showCode, setShowCode] = useState(false);
  const button = (icon: "file-code" | "arrow-expand01", words: string, label: string, onPress: () => void, pressed?: boolean) => (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      accessibilityState={pressed === undefined ? undefined : { selected: pressed }}
      onPress={onPress}
      style={({ pressed: down, hovered }: PressState) => [
        styles.line,
        {
          gap: theme.space.sm,
          minHeight: theme.size.touch,
          paddingHorizontal: theme.space.lg,
          borderRadius: theme.radius.lg,
        },
        (down || hovered || pressed) && { backgroundColor: theme.color.fillHover },
      ]}
    >
      <Icon name={icon} size={14} tone="textMuted" />
      <Text variant="buttonSmall" tone="textMuted">
        {words}
      </Text>
    </Pressable>
  );
  return (
    <View style={[styles.box, { backgroundColor: theme.color.sheet, borderColor: theme.color.borderSubtle, borderRadius: theme.radius.lg }]}>
      {showCode ? (
        <ScrollView horizontal contentContainerStyle={{ padding: theme.space.lg }}>
          <Text variant="code" selectable>
            {code}
          </Text>
        </ScrollView>
      ) : (
        <HtmlFrame html={drawingPage(d, theme)} title={d.title} kind="drawing" fit />
      )}
      <View style={[styles.line, styles.between, { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: theme.color.borderSubtle, paddingLeft: theme.space.lg }]}>
        <Text variant="caption" tone="textFaint" numberOfLines={1} style={styles.grow}>
          {d.caption}
        </Text>
        {button("file-code", showCode ? d.kind : "Code", showCode ? `Show the ${d.kind.toLowerCase()}` : "Show the code", () => setShowCode(!showCode), showCode)}
        {button("arrow-expand01", "Open", `Open the ${d.kind.toLowerCase()}`, () => onOpen(d))}
      </View>
    </View>
  );
}

/**
 * An artifact full screen. The agent's page runs where it can reach nothing
 * of the app: a web view of its own on iOS and Android, a sandboxed frame on
 * the web (HtmlFrame).
 */
export function ArtifactView({ name, page, onClose }: { name: string; page: ArtifactPage | null; onClose: () => void }) {
  const theme = useTheme();
  const title = page?.title || name;
  let body;
  if (page?.error)
    body = (
      <View accessibilityRole="alert" style={{ padding: theme.space.xl }}>
        <Text tone="textSubtle">{`Could not open the artifact: ${page.error}`}</Text>
      </View>
    );
  else if (page?.html === undefined) body = <Loading what="Opening the artifact" />;
  else body = <HtmlFrame key={page.id} html={page.html} title={title} kind="page" style={styles.grow} />;
  return (
    <Overlay open title={title} onClose={onClose}>
      {body}
    </Overlay>
  );
}

const styles = StyleSheet.create({
  grow: { flex: 1 },
  line: { flexDirection: "row", alignItems: "center" },
  between: { justifyContent: "space-between" },
  box: { borderWidth: StyleSheet.hairlineWidth, overflow: "hidden" },
});
