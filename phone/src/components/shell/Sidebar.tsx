import { useNavigate, useRouterState } from "@tanstack/react-router";
import { useMe } from "../../../../mobile/src/lib/account";
import { ago, statusLabel } from "../../../../mobile/src/lib/format";
import { Icon } from "../../lib/icons";
import { useLink } from "../../../../mobile/src/lib/link";
import type { InboxSession } from "../../../../mobile/src/lib/model";
import { inboxGroups } from "../../../../mobile/src/lib/sessions";
import { mode } from "../../../../mobile/src/lib/start";
import { PlusButton } from "../PlusMenu";
import { StatusMark, useOpenSession } from "../SessionRow";
import { ComputerPicker, useAskSignOut } from "./ComputerPicker";
import { WIDE_TABS } from "./Rail";

function Row({ s, on }: { s: InboxSession; on: boolean }) {
  const openSession = useOpenSession();
  const status = s.status ?? "idle";
  const where = [s.project, s.env && s.env !== s.project ? s.env : "", ago(s.updated ?? 0)].filter(Boolean).join(" · ");
  return (
    <button type="button" className={`sbrow${on ? " on" : ""}`} aria-current={on ? "page" : undefined} onClick={() => !on && openSession(s.id)}>
      <span className="sbmark">
        <StatusMark status={status} />
      </span>
      <span className="sbbody">
        <span className="sbt">{s.title || "Untitled session"}</span>
        <span className="sbs">{where}</span>
      </span>
      <span className={`sbstate ${status}`}>{statusLabel(status)}</span>
    </button>
  );
}

function Group({ name, items, open }: { name: string; items: InboxSession[]; open: string }) {
  if (!items.length) return null;
  return (
    <div className="sbgroup">
      <h2>{name}</h2>
      {items.map((s) => (
        <Row key={s.id} s={s} on={s.id === open} />
      ))}
    </div>
  );
}

function Account() {
  const me = useMe(true);
  const askSignOut = useAskSignOut();
  const login = me.data?.me?.login;
  if (!login) return null;
  return (
    <footer className="sbfoot">
      <span className="sbav" aria-hidden="true">
        {login[0].toUpperCase()}
      </span>
      <span className="sblogin">{login}</span>
      <button type="button" className="btn ghost small" onClick={askSignOut}>
        Sign out
      </button>
    </footer>
  );
}

/** A desktop's column on the left: the computer, the tabs and every live session. */
export function Sidebar() {
  const navigate = useNavigate();
  const path = useRouterState({ select: (s) => s.location.pathname });
  const inbox = useLink((s) => s.inbox);
  const canStart = useLink((s) => s.connected && s.places.length > 0);
  const { needs, working, recent, older } = inboxGroups(inbox);
  const open = /^\/s\/([^/]+)$/.exec(path)?.[1];
  const openId = open ? decodeURIComponent(open) : "";
  // A session open is lit under Sessions, the sidebar's list being part of
  // it, but only the session is the current page.
  const tabOn = (to: string) => path === to || (to === "/inbox" && !!openId);

  return (
    <aside className="sidebar">
      <div className="sbhead">
        <img src="icon-small.svg" alt="" />
        <b>Arakun</b>
      </div>
      <ComputerPicker look="card" />
      <nav className="sbtabs" aria-label="Tabs">
        {WIDE_TABS.map((t) => {
          const on = tabOn(t.to);
          const count = t.to === "/inbox" ? needs.length : 0;
          return (
            <button key={t.to} type="button" className={`sbtab${on ? " on" : ""}`} aria-label={t.label} aria-current={path === t.to ? "page" : undefined} onClick={() => path !== t.to && void navigate({ to: t.to })}>
              <Icon name={t.icon} />
              <span className="grow">{t.label}</span>
              {count ? (
                <span className={`sbcount${t.to === "/inbox" ? " needs" : ""}`}>
                  {t.to === "/inbox" ? <span className="dot needs" /> : null}
                  {count}
                </span>
              ) : null}
            </button>
          );
        })}
      </nav>
      <section className="sblist" aria-label="Sessions">
        <PlusButton disabled={!canStart} className="sbnew" label />
        <Group name="Needs you" items={needs} open={openId} />
        <Group name="Working" items={working} open={openId} />
        <Group name="Done" items={recent} open={openId} />
        {older > 0 ? (
          <button type="button" className="sbmore" onClick={() => void navigate({ to: "/inbox" })}>
            All sessions, {older} older
          </button>
        ) : null}
      </section>
      {mode() === "account" ? <Account /> : null}
    </aside>
  );
}
