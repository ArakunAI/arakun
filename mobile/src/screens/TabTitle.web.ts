import { usePathname } from "expo-router";
import { useEffect } from "react";

import { useLink } from "../lib/link";
import { tabTitle } from "../lib/tabTitle";

/** Names the browser's tab after the session in it, so it is found among the others. */
export function TabTitle(): null {
  const path = usePathname();
  const title = useLink((s) => tabTitle(s.inbox, path));
  useEffect(() => {
    document.title = title;
    return () => {
      document.title = "Arakun";
    };
  }, [title]);
  return null;
}
