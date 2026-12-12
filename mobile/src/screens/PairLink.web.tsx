// /pair on the page. Served by the computer itself, it pairs this browser
// with a code; the native app's pairing links (arakun://pair) never reach a
// browser, so on the account host there is nothing to pair here.
import { Redirect } from "expo-router";

import { useAccount } from "../account/AccountProvider";
import { PairCode } from "./Arrival";

export function PairLink() {
  const { way } = useAccount();
  return way === "local" ? <PairCode /> : <Redirect href="/" />;
}
