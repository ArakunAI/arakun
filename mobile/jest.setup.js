// expo-router gives the app its safe area; a test renders a part alone.
jest.mock("react-native-safe-area-context", () => require("react-native-safe-area-context/jest/mock").default);
