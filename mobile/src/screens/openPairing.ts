// What a pairing link does, wherever it came from: scanned, pasted, or opened
// as arakun://pair?link=… by another app. It never acts on its own: an old
// relay link gets its sentence, and a link to a computer's own page opens in
// the browser, which pairs there, only after a yes.
import { Alert, Linking } from "react-native";

import { toast } from "../ui";
import { NOT_A_LINK_SENTENCE, pairingText, RELAY_LINK_SENTENCE } from "./pairing";

/** Acts on `text`; `done` runs once the person has answered, or at once when there is nothing to ask. */
export function openPairing(text: string, done: () => void): void {
  const p = pairingText(text);
  if (p.k !== "direct") {
    toast(p.k === "relay" ? RELAY_LINK_SENTENCE : NOT_A_LINK_SENTENCE);
    return done();
  }
  Alert.alert(
    "Open this computer's page?",
    `A link asks to open the page of ${p.host} in the browser, to pair the browser with it. Only go on if you opened it from Arakun on your own computer.`,
    [
      { text: "Cancel", style: "cancel", onPress: done },
      { text: "Open", onPress: () => void Linking.openURL(p.url).finally(done) },
    ],
    { cancelable: true, onDismiss: done },
  );
}
