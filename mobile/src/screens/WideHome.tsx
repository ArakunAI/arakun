// The pane next to the sidebar with no session open.
import { useRouter } from "expo-router";
import { useContext, useEffect, useState } from "react";

import { LinkContext, useLink } from "../lib/link";
import { listed, needsYou } from "../lib/sessions";
import { openSession } from "../lib/start";
import { NewSession } from "./NewSession";
import { Reaching, useHeard } from "./SessionList";

// Whether the pane has shown a screen of its own yet. On the way in it opens
// what needs you; after that, coming back here is to start something.
let arrived = false;

// The screens on the way in, before a computer's sessions show.
const ON_THE_WAY = ["/", "/signin", "/pair", "/computers", "/all"];

export function noteArrived(path: string): void {
  if (!ON_THE_WAY.includes(path)) arrived = true;
}

/** On the way in, the first session that needs you; else a new session's message. */
export function WideHome() {
  const router = useRouter();
  const link = useContext(LinkContext);
  const heard = useHeard();
  const first = useLink((s) => listed(s.inbox).find(needsYou)?.id);
  // Settled by the first list: a session that asks later must not take the
  // screen from a message half written.
  const [stay, setStay] = useState(arrived);
  if (heard && !first && !stay) setStay(true);
  useEffect(() => {
    if (!first || stay) return;
    if (link) openSession(link, first);
    router.replace({ pathname: "/s/[session]", params: { session: first } });
  }, [first, stay, link, router]);
  if (!heard) return <Reaching />;
  return stay ? <NewSession /> : null;
}
