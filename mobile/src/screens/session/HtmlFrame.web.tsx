// The web's HtmlFrame: react-native-webview has no web build, and a browser
// has frames of its own. The agent's page runs in a sandboxed frame, an
// origin of its own that can reach nothing of the app; our drawings are
// placed in the page as they are.

import type { StyleProp, ViewStyle } from "react-native";
import { View } from "react-native";

import type { HtmlFrameProps } from "./HtmlFrame";

export type { HtmlFrameProps };

/**
 * What the agent's page may do, as the phone page's frame: run its scripts,
 * open links as pages of their own, show dialogs and send forms. Without
 * allow-same-origin its origin is opaque. A srcdoc frame keeps the app's
 * content security policy, which the phone page's frame.html did not.
 */
export const ARTIFACT_SANDBOX = "allow-scripts allow-popups allow-popups-to-escape-sandbox allow-modals allow-forms";

export function HtmlFrame({ html, title, kind, style }: HtmlFrameProps) {
  if (kind === "page") {
    return (
      <View style={[{ flex: 1 }, style as StyleProp<ViewStyle>]}>
        <iframe title={title} srcDoc={html} sandbox={ARTIFACT_SANDBOX} style={{ flex: 1, width: "100%", height: "100%", border: 0 }} />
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
