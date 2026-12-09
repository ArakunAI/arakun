// A page of HTML inside the session: an artifact the agent wrote, or one of
// our drawings. On iOS and Android it is a web view, a browser of its own
// that can reach nothing of the app (its keys, its storage, its link).

import { useState } from "react";
import { Linking, type StyleProp, type ViewStyle } from "react-native";
import { WebView, type WebViewMessageEvent } from "react-native-webview";
import type { ShouldStartLoadRequest } from "react-native-webview/lib/WebViewTypes";

export interface HtmlFrameProps {
  /** The whole page. */
  html: string;
  /** What it is, for screen readers. */
  title: string;
  /** `page`: the agent's, which runs its own scripts; `drawing`: ours, from diagrams.js. */
  kind: "page" | "drawing";
  /** As tall as what is in it, with no scroll of its own: a drawing in the transcript. */
  fit?: boolean;
  style?: StyleProp<ViewStyle>;
}

// The page says how tall it is, so it can sit in the transcript.
const HEIGHT = `(function () {
  var say = function () { window.ReactNativeWebView.postMessage(String(document.body.scrollHeight)); };
  say();
  window.addEventListener("resize", say);
})(); true;`;

// Where the page itself loads, before anything it navigates to.
const OWN = /^(about:|data:)/;

/** Links leave for the browser, as pages of their own, the way the phone page's frame opens them. */
function stay(req: ShouldStartLoadRequest): boolean {
  if (req.isTopFrame === false || OWN.test(req.url)) return true;
  void Linking.openURL(req.url);
  return false;
}

export function HtmlFrame({ html, title, fit = false, style }: HtmlFrameProps) {
  const [height, setHeight] = useState<number | null>(null);
  const onMessage = (ev: WebViewMessageEvent) => {
    const h = Number(ev.nativeEvent.data);
    if (h > 0) setHeight(h);
  };
  return (
    <WebView
      accessibilityLabel={title}
      source={{ html }}
      originWhitelist={["about:*", "data:*"]}
      onShouldStartLoadWithRequest={stay}
      onOpenWindow={(ev) => void Linking.openURL(ev.nativeEvent.targetUrl)}
      // Nothing it keeps outlives it, and no cookie of another page reaches it.
      incognito
      allowFileAccess={false}
      injectedJavaScript={fit ? HEIGHT : undefined}
      onMessage={fit ? onMessage : undefined}
      scrollEnabled={!fit}
      style={[{ backgroundColor: "transparent" }, fit && height ? { height } : null, style]}
    />
  );
}
