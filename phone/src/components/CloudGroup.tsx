// The cloud environments on the Computers screen. An account with the `cloud`
// flag sees each of its environments by name and why it stopped, and the hours
// left this month, which they share. It makes another while its plan has room,
// wakes, stops or removes each, and chooses how long one task may run on each.
// A sleeping one says how long its disk is kept: 30 days from the last sleep or wake.
// Any other account sees the request for access instead, and where its request
// stands; without a linked GitHub account, why it can't ask.

import { useState } from "react";
import {
  accessLine,
  canAsk,
  canMake,
  CLOUD_PRIVACY_URL,
  CLOUD_TERMS_URL,
  type CloudMachine,
  cloudRemoveQuestion,
  diskLine,
  GITHUB_TEXT,
  limitLabel,
  machineLine,
  makeLine,
  MAX_REASON,
  NO_LIMIT_TEXT,
  RUN_LIMITS,
  type Usage,
  usageLine,
  useAskAccess,
  useCloudAccess,
  useCloudMachines,
  useCloudUsage,
  useMachineAction,
  useMakeMachine,
  useSetRunLimit,
} from "../../../mobile/src/lib/cloud";
import { Icon } from "../lib/icons";
import { toast } from "../../../mobile/src/lib/toast";
import "./CloudGroup.css";

/** The request for access, with an optional reason for the reviewer. Asking agrees to `terms`, the version the service named. */
function AskForm({ terms }: { terms?: string }) {
  const [reason, setReason] = useState("");
  const ask = useAskAccess();
  return (
    <form
      className="cloud-form"
      onSubmit={(e) => {
        e.preventDefault();
        ask.mutate({ reason: reason.trim(), terms }, { onSuccess: () => toast("Asked for access") });
      }}
    >
      <textarea
        rows={3}
        maxLength={MAX_REASON}
        placeholder="What would you use it for? (optional)"
        aria-label="What you would use it for"
        value={reason}
        disabled={ask.isPending}
        onChange={(e) => setReason(e.target.value)}
      />
      <span className="rs">Asking means you agree to the terms for cloud environments and to what is kept about them.</span>
      <div className="cloud-links">
        <a href={CLOUD_TERMS_URL} target="_blank" rel="noopener noreferrer">
          Read the terms
        </a>
        <a href={CLOUD_PRIVACY_URL} target="_blank" rel="noopener noreferrer">
          Read what is kept
        </a>
      </div>
      <div className="cloud-buttons">
        <button type="submit" className="btn outline small" disabled={ask.isPending}>
          {ask.isPending ? "Asking…" : "Ask for access"}
        </button>
      </div>
      {ask.isError ? <div className="cloud-err">{ask.error.message}</div> : null}
    </form>
  );
}

/** How long one task may run before the environment sleeps; the plan's default is marked until the owner chooses. */
function RunLimit({ m }: { m: CloudMachine }) {
  const set = useSetRunLimit();
  const value = m.run_limit_minutes;
  if (value === undefined) return null;
  // A plan's default can be a length the owner cannot choose: it gets its own chip while it holds.
  const choices = m.run_limit_default && !RUN_LIMITS.includes(value) ? [value, ...RUN_LIMITS] : RUN_LIMITS;
  return (
    <span className="cloud-limit">
      <span className="cloud-limit-title">Sleep after</span>
      <span className="chips" role="group" aria-label="Sleep after">
        {choices.map((n) => {
          const on = n === value;
          return (
            <button
              key={String(n)}
              type="button"
              className={`chip${on ? " on" : ""}`}
              aria-pressed={on}
              disabled={set.isPending}
              onClick={() => {
                if (!on) set.mutate({ m, minutes: n });
              }}
            >
              {limitLabel(n)}
              {on && m.run_limit_default ? " (plan default)" : ""}
            </button>
          );
        })}
      </span>
      {value === null ? <span className="rs">{NO_LIMIT_TEXT}</span> : null}
      {set.isError ? <span className="cloud-err">{set.error.message}</span> : null}
    </span>
  );
}

function MachineRow({ m, usage }: { m: CloudMachine; usage: Usage | null }) {
  const act = useMachineAction();
  const busy = act.isPending;
  const remove = () => {
    if (confirm(cloudRemoveQuestion(m.name))) act.mutate({ m, action: "remove" });
  };
  // A stop the operator or the allowance made is lifted only there: waking would be refused.
  const canWake = !m.running && (m.stopped === null || m.stopped === "task_cap");
  const disk = diskLine(m);
  return (
    <div className="prow cloud-row">
      <span className="ricon">
        <Icon name="cloud" size={20} />
      </span>
      <span className="rbody">
        <span className="rt">{m.name}</span>
        <span className="rs">{machineLine(m, usage)}</span>
        {disk ? <span className="rs">{disk}</span> : null}
        {act.isError ? <span className="cloud-err">{act.error.message}</span> : null}
        <span className="cloud-buttons">
          {m.running ? (
            <button className="btn outline small" disabled={busy} onClick={() => act.mutate({ m, action: "sleep" })}>
              {busy && act.variables?.action === "sleep" ? "Stopping…" : "Stop"}
            </button>
          ) : canWake ? (
            <button className="btn outline small" disabled={busy} onClick={() => act.mutate({ m, action: "wake" })}>
              {busy && act.variables?.action === "wake" ? "Waking…" : "Wake"}
            </button>
          ) : null}
          <button className="btn ghost small" disabled={busy} aria-label={`Remove ${m.name}`} onClick={remove}>
            Remove
          </button>
        </span>
        <RunLimit m={m} />
      </span>
    </div>
  );
}

/** The group, on the account host once signed in; `flagged` is whether the account has the `cloud` flag. */
export function CloudGroup({ flagged }: { flagged: boolean }) {
  const access = useCloudAccess(!flagged);
  const machines = useCloudMachines(flagged);
  const usage = useCloudUsage(flagged);
  const make = useMakeMachine();

  let rows;
  if (flagged) {
    // Not set up on this host: nothing to offer.
    if (machines.data == null) return null;
    const u = usage.data ?? null;
    rows = (
      <>
        {machines.data.map((m) => (
          <MachineRow key={m.label} m={m} usage={u} />
        ))}
        {canMake(machines.data, u) ? (
          <div className="prow cloud-row">
            <span className="ricon">
              <Icon name="cloud" size={20} />
            </span>
            <span className="rbody">
              <span className="rt">New cloud environment</span>
              <span className="rs">{makeLine(machines.data, u)}</span>
              {make.isError ? <span className="cloud-err">{make.error.message}</span> : null}
              <span className="cloud-buttons">
                <button className="btn outline small" disabled={make.isPending} onClick={() => make.mutate()}>
                  {make.isPending ? "Making…" : machines.data.length === 0 ? "Make one" : "Make another"}
                </button>
              </span>
            </span>
          </div>
        ) : make.isError ? (
          // Refused because the list filled up meanwhile: the row above is gone, the reason stays.
          <div className="prow cloud-row">
            <span className="ricon">
              <Icon name="cloud" size={20} />
            </span>
            <span className="rbody">
              <span className="cloud-err">{make.error.message}</span>
            </span>
          </div>
        ) : null}
        {u ? (
          <div className="prow">
            <span className="ricon">
              <Icon name="gauge" size={20} />
            </span>
            <span className="rbody">
              <span className="rt">{usageLine(u)}</span>
              {u.message ? <span className="rs">{u.message}</span> : null}
            </span>
          </div>
        ) : null}
      </>
    );
  } else {
    const a = access.data;
    if (!a) return null;
    rows = (
      <div className="prow cloud-row">
        <span className="ricon">
          <Icon name="cloud" size={20} />
        </span>
        <span className="rbody">
          <span className="rt">Cloud environments</span>
          <span className="rs">{accessLine(a)}</span>
          {a.github === false ? <span className="rs">{GITHUB_TEXT}</span> : canAsk(a) ? <AskForm terms={a.terms} /> : null}
        </span>
      </div>
    );
  }
  return (
    <section className="group">
      <div className="glabel">Cloud</div>
      <div className="gbox">{rows}</div>
    </section>
  );
}
