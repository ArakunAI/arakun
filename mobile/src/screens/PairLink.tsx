// arakun://pair?link=<link>: a pairing link another app opened. Any web page
// or message can open one, so it never acts on its own: an old relay link gets
// its sentence, and a link to a computer's own page opens in the browser only
// after a yes. Then back to where the app was.
import { useLocalSearchParams, useRouter } from "expo-router";
import { useEffect } from "react";
import { Alert, Linking } from "react-native";

import { toast } from "../ui";
import { NOT_A_LINK_SENTENCE, pairingText, RELAY_LINK_SENTENCE } from "./pairing";

export function PairLink() {
  const { link } = useLocalSearchParams<{ link?: string }>();
  const router = useRouter();

  useEffect(() => {
    const leave = () => (router.canGoBack() ? router.back() : router.replace("/"));
    const p = pairingText(link ?? "");
    if (p.k !== "direct") {
      toast(p.k === "relay" ? RELAY_LINK_SENTENCE : NOT_A_LINK_SENTENCE);
      return leave();
    }
    Alert.alert(
      "Open this computer's page?",
      `A link asks to open the page of ${p.host} in the browser, to pair the browser with it. Only go on if you opened it from Arakun on your own computer.`,
      [
        { text: "Cancel", style: "cancel", onPress: leave },
        { text: "Open", onPress: () => void Linking.openURL(p.url).finally(leave) },
      ],
      { cancelable: true, onDismiss: leave },
    );
  }, [link, router]);

  return null;
}
