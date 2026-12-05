import { useContext, useState } from "react";

import { LinkContext } from "../lib/link";
import { demoLink } from "../screens/demo";
import { SessionList } from "../screens/SessionList";

export default function Home() {
  const link = useContext(LinkContext);
  // Until sign-in and pairing (ARAKUN-1042) put a computer's link above the
  // routes, the list shows made-up sessions.
  const [demo] = useState(() => (link ? null : demoLink()));
  if (link) return <SessionList />;
  return (
    <LinkContext.Provider value={demo}>
      <SessionList />
    </LinkContext.Provider>
  );
}
