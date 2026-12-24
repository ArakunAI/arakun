// Opens a page whose address has to be asked for first, in the phone's browser.
import { Linking } from "react-native";

export async function openLater(address: () => Promise<string | null>): Promise<void> {
  const url = await address();
  if (url) await Linking.openURL(url);
}
