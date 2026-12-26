import { Platform } from "react-native";

/** Where the app runs, at the end of a sentence: the page also runs on a laptop. */
export const HERE = Platform.OS === "web" ? "in this browser" : "on this phone";
