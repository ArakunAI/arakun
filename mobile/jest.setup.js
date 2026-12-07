// expo-router gives the app its safe area; a test renders a part alone.
jest.mock("react-native-safe-area-context", () => require("react-native-safe-area-context/jest/mock").default);

// A web view is a native browser, which a test has none of: it stands in as a
// view that keeps its props, so a test can read the page it was given.
jest.mock("react-native-webview", () => {
  const { View } = require("react-native");
  const WebView = (props) => require("react").createElement(View, { testID: "webview", ...props });
  return { __esModule: true, default: WebView, WebView };
});
