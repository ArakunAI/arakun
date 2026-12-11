// arakun://pair?link=<link>: a pairing link another app opened. Any web page
// or message can open one, so it goes through openPairing, then back to where
// the app was.
import { useLocalSearchParams, useRouter } from "expo-router";
import { useEffect } from "react";

import { openPairing } from "./openPairing";

export function PairLink() {
  const { link } = useLocalSearchParams<{ link?: string }>();
  const router = useRouter();

  useEffect(() => {
    openPairing(link ?? "", () => (router.canGoBack() ? router.back() : router.replace("/")));
  }, [link, router]);

  return null;
}
