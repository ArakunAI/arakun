// expo-router gives the app its safe area; a test renders a part alone.
jest.mock("react-native-safe-area-context", () => require("react-native-safe-area-context/jest/mock").default);

// A web view is a native browser, which a test has none of: it stands in as a
// view that keeps its props, so a test can read the page it was given.
jest.mock("react-native-webview", () => {
  const { View } = require("react-native");
  const WebView = (props) => require("react").createElement(View, { testID: "webview", ...props });
  return { __esModule: true, default: WebView, WebView };
});

// The system's notifications have no native side in a test: notices are
// allowed but not yet asked for, and nothing is ever shown or tapped.
jest.mock("expo-notifications", () => ({
  AndroidImportance: { DEFAULT: 3, HIGH: 4 },
  DEFAULT_ACTION_IDENTIFIER: "expo.modules.notifications.actions.DEFAULT",
  getPermissionsAsync: jest.fn(async () => ({ granted: false, canAskAgain: true })),
  requestPermissionsAsync: jest.fn(async () => ({ granted: true, canAskAgain: true })),
  getDevicePushTokenAsync: jest.fn(async () => ({ type: "ios", data: "00ab" })),
  setNotificationChannelAsync: jest.fn(async () => null),
  setNotificationCategoryAsync: jest.fn(async () => null),
  setNotificationHandler: jest.fn(),
  scheduleNotificationAsync: jest.fn(async () => ""),
  dismissNotificationAsync: jest.fn(async () => {}),
  addNotificationResponseReceivedListener: jest.fn(() => ({ remove: jest.fn() })),
  getLastNotificationResponse: jest.fn(() => null),
  clearLastNotificationResponse: jest.fn(),
  registerTaskAsync: jest.fn(async () => null),
}));

// No camera in a test: it is allowed, and shows as a view that keeps its props,
// so a test can scan by calling onBarcodeScanned.
jest.mock("expo-camera", () => {
  const { View } = require("react-native");
  const CameraView = (props) => require("react").createElement(View, { testID: "camera", ...props });
  return { CameraView, useCameraPermissions: () => [{ granted: true, canAskAgain: true }, jest.fn()] };
});

// No motor in a test: each tap is a call a test can count.
jest.mock("expo-haptics", () => ({
  NotificationFeedbackType: { Success: "success", Warning: "warning", Error: "error" },
  ImpactFeedbackStyle: { Light: "light", Medium: "medium", Heavy: "heavy", Rigid: "rigid", Soft: "soft" },
  notificationAsync: jest.fn(async () => {}),
  impactAsync: jest.fn(async () => {}),
  selectionAsync: jest.fn(async () => {}),
}));
