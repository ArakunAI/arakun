// The home screen: one list of the computer's sessions, as docs/design.md
// "Navigation on mobile" has it. What needs you comes first, then the rest
// by project, with search above. On a phone the computer's name is the
// title, the account button sits at the top right and the + floats at the
// bottom right; a session opens over the list. Next to the rail or the
// sidebar, those hold the computer, the account and the +.

import { useContext, useState } from "react";
import { NoticeBanners } from "../components/NoticeBanners";
import { NewSessionFab } from "../components/PlusMenu";
import { SessionRow } from "../components/SessionRow";
import { SetupCards } from "../components/SetupCards";
import { AccountButton } from "../components/shell/AccountSheet";
import { ComputerTitle } from "../components/shell/ComputerPicker";
import { Empty, Failed, Loading } from "../components/states";
import { StatusBar } from "../components/StatusBar";
import { useMe } from "../../../mobile/src/lib/account";
import { clock } from "../../../mobile/src/lib/format";
import { Icon } from "../lib/icons";
import { LinkContext, useLink } from "../../../mobile/src/lib/link";
import type { InboxSession } from "../../../mobile/src/lib/model";
import { connecting, connectingHint, listGroups } from "../../../mobile/src/lib/sessions";
import { mode } from "../../../mobile/src/lib/start";
import { useWidth } from "../lib/useWidth";
import "./list.css";

function Group({ name, needs, rows }: { name: string; needs?: boolean; rows: InboxSession[] }) {
  return (
    <section className={`lgroup${needs ? " needs" : ""}`} aria-label={name}>
      <h2>{needs ? `${name} · ${rows.length}` : name}</h2>
      {rows.map((s) => (
        <SessionRow key={s.id} s={s} />
      ))}
    </section>
  );
}

/** What the list holds: the sessions, or why there are none. */
function Body({ query }: { query: string }) {
  const link = useContext(LinkContext);
  const inbox = useLink((s) => s.inbox);
  const connected = useLink((s) => s.connected);
  const host = useLink((s) => s.host);
  const pcOffline = useLink((s) => s.pcOffline);
  // The computer names itself with its first list: till then nothing is known.
  const heard = !!host || inbox.length > 0;

  if (!heard) {
    if (pcOffline)
      return (
        <Failed
          title={`Couldn't reach ${host || "the computer"}`}
          why={`Arakun on it has been away since ${clock(pcOffline)}.`}
          onRetry={() => link?.retryNow()}
        />
      );
    return connected ? <Loading what="Reading sessions" /> : <Loading what={connecting({ pcOffline, host })} hint={connectingHint()} />;
  }
  if (!inbox.length) return <Empty title="No sessions yet" hint="Start one with +, or on the computer." />;

  const { needs, projects, loose, found } = listGroups(inbox, query);
  if (!found)
    return (
      <div className="empty">
        <div className="etitle">No sessions match “{query.trim()}”</div>
      </div>
    );
  return (
    <>
      {needs.length ? <Group name="Needs you" needs rows={needs} /> : null}
      {projects.map((p) => (
        <Group key={p.name} name={p.name || "No project"} rows={p.rows} />
      ))}
      {loose.length ? <Group name="Other" rows={loose} /> : null}
    </>
  );
}

export function SessionList() {
  const phone = useWidth() === "phone";
  const me = useMe(mode() === "account");
  const notices = me.data && me.data.screen !== "signin" ? me.data.me?.notices || [] : [];
  const [query, setQuery] = useState("");

  return (
    <div className="screen" data-screen="list">
      <StatusBar />
      <header className="listhead">
        {phone ? <ComputerTitle /> : <h1 className="ltitle">Sessions</h1>}
        {phone ? <AccountButton /> : null}
      </header>
      <label className="search">
        <Icon name="search" />
        <input type="search" placeholder="Search sessions" aria-label="Search sessions" autoComplete="off" value={query} onChange={(e) => setQuery(e.target.value)} />
      </label>
      <div className="list">
        <NoticeBanners notices={notices} />
        <SetupCards />
        <Body query={query} />
      </div>
      {phone ? <NewSessionFab /> : null}
    </div>
  );
}
