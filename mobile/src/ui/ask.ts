// A question with buttons, before something that cannot be undone. The system's
// dialog on iOS and Android; the page has its own (ask.web.ts), as
// react-native-web's Alert shows nothing.
import { Alert } from "react-native";

export const ask: typeof Alert.alert = (...args) => Alert.alert(...args);
