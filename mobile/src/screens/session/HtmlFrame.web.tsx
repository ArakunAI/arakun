// The web's HtmlFrame: react-native-webview has no web build, and a browser
// has frames of its own. The agent's page runs in a sandboxed frame, an
// origin of its own that can reach nothing of the app; our drawings are
// placed in the page as they are.

import { useRef, type SyntheticEvent } from "react";
import type { StyleProp, ViewStyle } from "react-native";
import { View } from "react-native";

import type { HtmlFrameProps } from "./HtmlFrame";

export type { HtmlFrameProps };

/**
 * Where the agent's page runs: public/frame.html, which both servers send
 * with a sandbox policy of its own. A srcdoc frame would keep the app's
 * policy, under which the page's own scripts do not run.
 */
export const ARTIFACT_FRAME = "/frame.html";

/**
 * What the agent's page may do: run its scripts, open links as pages of their
 * own, show dialogs and send forms. Without allow-same-origin its origin is
 * opaque.
 */
export const ARTIFACT_SANDBOX = "allow-scripts allow-popups allow-popups-to-escape-sandbox allow-modals allow-forms";

/**
 * The agent's page, handed to frame.html once it has loaded. Each frame gets
 * it on its first load only: a later load is the page itself, or a site it
 * went to, and gets nothing.
 */
function PageFrame({ html, title }: { html: string; title: string }) {
  const handed = useRef<HTMLIFrameElement | null>(null);
  const hand = (ev: SyntheticEvent<HTMLIFrameElement>) => {
    const el = ev.currentTarget;
    const win = el.contentWindow;
    if (!win || handed.current === el) return;
    handed.current = el;
    // The frame's origin is opaque, so it can only be named as "*"; the
    // window it goes to is the frame's own.
    win.postMessage({ html }, "*");
  };
  // A new page is a new frame, which frame.html loads afresh.
  return <iframe key={html} title={title} src={ARTIFACT_FRAME} sandbox={ARTIFACT_SANDBOX} onLoad={hand} style={{ flex: 1, width: "100%", height: "100%", border: 0 }} />;
}

export function HtmlFrame({ html, title, kind, style }: HtmlFrameProps) {
  if (kind === "page") {
    return (
      <View style={[{ flex: 1 }, style as StyleProp<ViewStyle>]}>
        <PageFrame html={html} title={title} />
      </View>
    );
  }
  // diagrams.js builds this markup itself: every piece of the agent's text
  // goes through its own esc() first, so it is ours, not the agent's.
  return (
    <View accessibilityLabel={title} style={style}>
      <div dangerouslySetInnerHTML={{ __html: html }} />
    </View>
  );
}
