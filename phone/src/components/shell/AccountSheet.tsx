// The account button at the top right of the list, and the sheet it opens:
// who is signed in, the computers, Plan limits, Settings and Reconnect, as
// docs/design.md "Navigation on mobile" lists them.

import { useNavigate } from "@tanstack/react-router";
import { type RefObject, useContext, useRef, useState } from "react";
import { pick, pickedMachine, useMachines, useMe } from "../../../../mobile/src/lib/account";
import type { Machine } from "../../../../mobile/src/lib/globals";
import { Icon, type IconName } from "../../lib/icons";
import { LinkContext, useLink } from "../../../../mobile/src/lib/link";
import { mode } from "../../../../mobile/src/lib/start";
import { toast } from "../../../../mobile/src/lib/toast";
import { ModalSheet } from "../ModalSheet";
import { seen, useAskSignOut } from "./ComputerPicker";

function Row({ icon, title, sub, on, danger, onClick }: { icon: IconName; title: string; sub?: string; on?: boolean; danger?: boolean; onClick?: () => void }) {
  const inner = (
    <>
      <span className="ricon">
        <Icon name={icon} size={20} />
      </span>
      <span className="rbody">
        <span className="rt">{title}</span>
        {sub ? <span className="rs">{sub}</span> : null}
      </span>
      {on ? <Icon name="check" size={16} /> : null}
    </>
  );
  const cls = `prow${danger ? " danger" : ""}`;
  return onClick ? (
    <button type="button" className={cls} aria-current={on ? "true" : undefined} onClick={onClick}>
      {inner}
    </button>
  ) : (
    <div className={cls}>{inner}</div>
  );
}

function Sheet({ onClose, returnTo }: { onClose: () => void; returnTo: RefObject<HTMLButtonElement | null> }) {
  const navigate = useNavigate();
  const link = useContext(LinkContext);
  const account = mode() === "account";
  const me = useMe(account);
  const machines = useMachines(account);
  const askSignOut = useAskSignOut();
  const host = useLink((s) => s.host);
  const connected = useLink((s) => s.connected);
  const login = me.data?.me?.login;
  const list: Machine[] = machines.data && "list" in machines.data ? machines.data.list : [];
  const current = pickedMachine()?.label;

  const go = (to: "/usage" | "/settings" | "/computers") => {
    onClose();
    void navigate({ to });
  };
  const choose = (m: Machine) => {
    onClose();
    if (m.label === current) return;
    pick(m);
    void navigate({ to: "/inbox" });
  };
  const reconnect = () => {
    onClose();
    link?.retryNow();
    toast("Reconnecting");
  };

  return (
    <ModalSheet title={account ? (login ?? "Account") : "This phone"} onClose={onClose} returnTo={returnTo}>
      <section className="group">
        <div className="glabel">Computers</div>
        <div className="gbox">
          {account ? (
            <>
              {list.map((m) => (
                <Row key={m.label} icon={m.kind === "server" ? "cloud" : "monitor"} title={m.name} sub={seen(m)} on={m.label === current} onClick={() => choose(m)} />
              ))}
              {machines.isPending ? <Row icon="monitor" title="Reading computers" /> : null}
              <Row icon="settings" title="Manage computers" onClick={() => go("/computers")} />
            </>
          ) : (
            <Row icon="monitor" title={host || location.hostname} sub={connected ? "Connected" : "Not connected"} on />
          )}
        </div>
      </section>
      <div className="gbox">
        <Row icon="gauge" title="Plan limits" sub="How much of each agent's plan is used" onClick={() => go("/usage")} />
        <Row icon="settings" title="Settings" onClick={() => go("/settings")} />
        <Row icon="refresh" title="Reconnect" onClick={reconnect} />
        {account ? <Row icon="unlink" title="Sign out" danger onClick={askSignOut} /> : null}
      </div>
    </ModalSheet>
  );
}

/** The round button at the top right: the account's initial, or the phone on the computer's own server. */
export function AccountButton() {
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const account = mode() === "account";
  const me = useMe(account);
  const login = account ? me.data?.me?.login : undefined;
  return (
    <>
      <button ref={button} type="button" className="iconbtn acct" aria-label="Account" aria-haspopup="dialog" aria-expanded={open} onClick={() => setOpen(true)}>
        {login ? <span aria-hidden="true">{login[0].toUpperCase()}</span> : <Icon name="phone" />}
      </button>
      {open ? <Sheet onClose={() => setOpen(false)} returnTo={button} /> : null}
    </>
  );
}
