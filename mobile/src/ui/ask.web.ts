// The browser's own dialog: react-native-web's Alert shows nothing, so a
// question asked through it would never be answered. One action and Cancel
// is OK and Cancel; a question with no action is a plain notice.
import type { Alert } from "react-native";

export const ask: typeof Alert.alert = (title, message, buttons) => {
  const text = [title, message].filter(Boolean).join("\n\n");
  const action = buttons?.find((b) => b.style !== "cancel");
  if (!action) return window.alert(text);
  if (window.confirm(text)) void action.onPress?.();
  else void buttons?.find((b) => b.style === "cancel")?.onPress?.();
};
