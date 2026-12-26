import { Fragment, useState, type ReactNode } from "react";
import { Image, Linking, Pressable, ScrollView, StyleSheet, View } from "react-native";

import { fontName, textStyles, useTheme, type Theme } from "../../theme";
import { Icon } from "../Icon";
import type { PressState } from "../pointer";
import { Text } from "../Text";
import { parse, plainText, type Block, type Cell, type Inline } from "./parse";

/** A table as written, for a reader that opens it whole. */
export interface TableData {
  head: string[];
  rows: string[][];
}

export interface MarkdownProps {
  src: string;
  /** A picture was tapped. */
  onPic?: (url: string, alt: string) => void;
  /**
   * Draws a picture; an image of the address as written when left out.
   * Through the relay a picture of the computer's is fetched apart, which
   * the screen's own part waits for.
   */
  renderPic?: (url: string, alt: string) => ReactNode;
  /** Open was pressed on a table. */
  onTable?: (table: TableData) => void;
  /** Draws a closed fenced block as a chart or diagram; null leaves it as code. */
  onDiagram?: (lang: string, code: string) => ReactNode | null;
  /** A link was pressed; the system opens it when left out. */
  onLink?: (url: string) => void;
}

type Handlers = Omit<MarkdownProps, "src">;

// Pictures stand on their own, no taller than this, as on the phone page.
const PIC_MAX = 360;

/** What an agent writes, drawn with React Native's own parts. */
export function Markdown({ src, ...h }: MarkdownProps) {
  const theme = useTheme();
  return <View style={{ gap: theme.space.sm }}>{parse(src).map((b, i) => block(b, i, h, theme))}</View>;
}

function block(b: Block, key: number, h: Handlers, theme: Theme): ReactNode {
  switch (b.t) {
    case "h":
      return (
        <Text key={key} variant="bodyStrong" accessibilityRole="header" style={{ fontFamily: fontName("sans", "600"), marginTop: theme.space.xs }}>
          {spans(b.kids, h, theme)}
        </Text>
      );
    case "p":
      return <Paragraph key={key} kids={b.kids} h={h} theme={theme} />;
    case "ul":
    case "ol":
      return (
        <View key={key} accessibilityRole="list" style={{ gap: theme.space.xxs }}>
          {b.items.map((item, j) => (
            <View key={j} style={[styles.row, { gap: theme.space.sm }]}>
              <Text tone="textSubtle" style={{ minWidth: theme.space.lg }}>
                {b.t === "ol" ? `${j + 1}.` : "•"}
              </Text>
              <Text style={styles.grow}>{spans(item, h, theme)}</Text>
            </View>
          ))}
        </View>
      );
    case "pre": {
      // Drawn only once the fence has closed: a block still streaming in
      // would redraw on every word.
      const drawn = b.closed && h.onDiagram ? h.onDiagram(b.lang, b.text) : null;
      if (drawn) return <Fragment key={key}>{drawn}</Fragment>;
      return (
        <ScrollView
          key={key}
          horizontal
          style={[styles.box, { backgroundColor: theme.color.raised, borderColor: theme.color.borderSubtle, borderRadius: theme.radius.lg }]}
          contentContainerStyle={{ padding: theme.space.lg }}
        >
          <Text variant="code" selectable>
            {b.text}
          </Text>
        </ScrollView>
      );
    }
    case "quote":
      return (
        <View key={key} style={{ borderLeftWidth: theme.space.xxs, borderLeftColor: theme.color.border, paddingLeft: theme.space.lg, gap: theme.space.sm }}>
          {b.blocks.map((q, j) => block(q, j, h, theme))}
        </View>
      );
    case "table":
      return <Table key={key} head={b.head} rows={b.rows} h={h} theme={theme} />;
  }
}

/** A paragraph: its words in one text, with pictures standing on their own between. */
function Paragraph({ kids, h, theme }: { kids: Inline[]; h: Handlers; theme: Theme }) {
  const parts: ReactNode[] = [];
  let run: Inline[] = [];
  const flush = () => {
    // A line break next to a picture would only add an empty line.
    const words = run.filter((k, i) => !(typeof k !== "string" && k.t === "br" && (i === 0 || i === run.length - 1)));
    if (words.length && plainText(words).trim()) parts.push(<Text key={parts.length}>{spans(words, h, theme)}</Text>);
    run = [];
  };
  for (const k of kids) {
    if (typeof k !== "string" && k.t === "pic") {
      flush();
      parts.push(<Pic key={parts.length} url={k.url} alt={k.alt} h={h} />);
    } else if (typeof k !== "string" && k.t === "a" && k.kids.some((c) => typeof c !== "string" && c.t === "pic")) {
      // A picture as the text of a link is still a picture, which opens the link.
      flush();
      const pic = k.kids.find((c) => typeof c !== "string" && c.t === "pic") as { url: string; alt: string };
      parts.push(<Pic key={parts.length} url={pic.url} alt={pic.alt} h={h} href={k.href} />);
    } else run.push(k);
  }
  flush();
  return <View style={{ gap: theme.space.sm }}>{parts}</View>;
}

function openLink(url: string, h: Handlers) {
  if (h.onLink) h.onLink(url);
  else void Linking.openURL(url);
}

/** Inline spans, nested in the paragraph's text. */
function spans(kids: Inline[], h: Handlers, theme: Theme): ReactNode[] {
  return kids.map((k, i) => {
    if (typeof k === "string") return k;
    switch (k.t) {
      case "br":
        return "\n";
      case "code":
        return (
          <Text key={i} style={[styles.code, { backgroundColor: theme.color.fillRaised }]}>
            {k.text}
          </Text>
        );
      case "pic":
        // A picture deep inside bold or a link's words: its description stands in.
        return k.alt;
      case "b":
        return (
          <Text key={i} style={{ fontFamily: fontName("sans", "600") }}>
            {spans(k.kids, h, theme)}
          </Text>
        );
      case "i":
        return (
          <Text key={i} style={styles.italic}>
            {spans(k.kids, h, theme)}
          </Text>
        );
      case "a":
        return (
          <Text key={i} accessibilityRole="link" onPress={() => openLink(k.href, h)} style={styles.link}>
            {spans(k.kids, h, theme)}
          </Text>
        );
    }
  });
}

function Pic({ url, alt, h, href }: { url: string; alt: string; h: Handlers; href?: string }) {
  const theme = useTheme();
  const [ratio, setRatio] = useState(4 / 3);
  const drawn = h.renderPic ? (
    h.renderPic(url, alt)
  ) : (
    <Image
      source={{ uri: url }}
      accessibilityIgnoresInvertColors
      onLoad={(e) => {
        const { width, height } = e.nativeEvent.source;
        if (width && height) setRatio(width / height);
      }}
      resizeMode="contain"
      style={{ width: "100%", aspectRatio: ratio, maxHeight: PIC_MAX, borderRadius: theme.radius.lg }}
    />
  );
  const press = href ? () => openLink(href, h) : h.onPic ? () => h.onPic!(url, alt) : undefined;
  if (!press) {
    return (
      <View accessible accessibilityRole="image" accessibilityLabel={alt || "Picture"}>
        {drawn}
      </View>
    );
  }
  return (
    <Pressable accessibilityRole={href ? "link" : "imagebutton"} accessibilityLabel={alt || "Picture"} onPress={press}>
      {drawn}
    </Pressable>
  );
}

function Table({ head, rows, h, theme }: { head: Cell[]; rows: Cell[][]; h: Handlers; theme: Theme }) {
  const n = rows.length;
  const line = { borderBottomWidth: StyleSheet.hairlineWidth, borderBottomColor: theme.color.borderSubtle };
  const pad = { paddingVertical: theme.space.md + theme.space.xxs, paddingHorizontal: theme.space.lg };
  const cell = (c: Cell, j: number, header: boolean) => (
    <View
      key={j}
      style={[
        pad,
        c.kind === "long" && { width: theme.space.xxxl * 7 },
      ]}
    >
      <Text
        variant={header ? "caption" : "body"}
        tone={header ? "textSubtle" : "text"}
        numberOfLines={c.kind === "long" ? undefined : 1}
        style={[c.kind === "num" && styles.num, header && { fontFamily: fontName("sans", "600") }]}
      >
        {spans(c.kids, h, theme)}
      </Text>
    </View>
  );
  // Each column is a column of cells, so the columns line up without
  // measuring text; a row takes the height of its tallest cell.
  const [heights, setHeights] = useState<number[]>([]);
  const grow = (r: number, height: number) =>
    setHeights((was) => {
      if ((was[r] ?? 0) >= height) return was;
      const next = [...was];
      next[r] = height;
      return next;
    });
  const columns = head.map((c, j) => [c, ...rows.map((r) => r[j] ?? { kids: [], kind: undefined, text: "" })]);
  return (
    <View style={[styles.box, { backgroundColor: theme.color.raised, borderColor: theme.color.borderSubtle, borderRadius: theme.radius.lg }]}>
      <View style={[styles.row, styles.between, line, { paddingLeft: theme.space.lg, paddingRight: theme.space.xs }]}>
        <Text variant="caption" tone="textFaint">
          {n} row{n === 1 ? "" : "s"} · {head.length} columns
        </Text>
        <Pressable
          accessibilityRole="button"
          accessibilityLabel="Open the table"
          onPress={() => h.onTable?.({ head: head.map((c) => c.text), rows: rows.map((r) => r.map((c) => c.text)) })}
          style={({ pressed, hovered }: PressState) => [
            styles.row,
            { minHeight: theme.size.touch, paddingHorizontal: theme.space.md, gap: theme.space.sm, borderRadius: theme.radius.lg },
            (pressed || hovered) && { backgroundColor: theme.color.fillHover },
          ]}
        >
          <Icon name="arrow-expand01" size={14} tone="textMuted" />
          <Text variant="buttonSmall" tone="textMuted">
            Open
          </Text>
        </Pressable>
      </View>
      <ScrollView horizontal>
        <View style={styles.row}>
          {columns.map((col, j) => (
            <View key={j} style={j === 0 && { borderRightWidth: StyleSheet.hairlineWidth, borderRightColor: theme.color.borderSubtle }}>
              {col.map((c, r) => (
                <View
                  key={r}
                  onLayout={(e) => grow(r, e.nativeEvent.layout.height)}
                  style={[{ minHeight: heights[r] }, r < col.length - 1 && line, r === 0 && { backgroundColor: theme.color.sheet }]}
                >
                  {cell(c, j, r === 0)}
                </View>
              ))}
            </View>
          ))}
        </View>
      </ScrollView>
    </View>
  );
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "flex-start" },
  between: { justifyContent: "space-between", alignItems: "center" },
  grow: { flex: 1 },
  box: { borderWidth: StyleSheet.hairlineWidth, overflow: "hidden" },
  code: { fontFamily: textStyles.code.fontFamily, fontSize: textStyles.code.fontSize },
  italic: { fontStyle: "italic" },
  link: { textDecorationLine: "underline" },
  num: { textAlign: "right", fontVariant: ["tabular-nums"] },
});
