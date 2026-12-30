// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Every cloud environment (a cloud machine in the code), whether it runs and why not, with Sleep per machine
// and the switch that stops them all.
import { useQuery } from "@tanstack/react-query";
import { Link, createFileRoute } from "@tanstack/react-router";
import { useState } from "react";
import { Confirm } from "../components/Confirm";
import { Time } from "../components/Time";
import { Badge, Copy, Empty, Failure, Loading, PageHead, Table } from "../components/ui";
import { duration } from "../format";
import { cloudMachinesQuery, cloudStopQuery, useResumeAll, useSleepMachine, useStopAll } from "../queries";
import type { CloudMachineRow, CloudStop } from "../types";

export const Route = createFileRoute("/cloud-environments")({
  component: CloudEnvironments,
});

const MAX_REASON = 500;

/// Why a machine may not run, in words. A limit the panel does not know is
/// shown as the Worker named it.
function why(stopped: string): string {
  if (stopped === "held") return "stopped for this account";
  if (stopped === "stopped_all") return "stopped for everyone";
  return stopped.replaceAll("_", " ");
}

const SIZES: Record<string, string> = { standard: "Standard", large: "Large", xlarge: "Extra large" };

/// The size it runs at, with the one its owner chose since for the next wake.
/// A size the panel does not know is shown as the Worker named it.
function sizeText({ size, running_size }: CloudMachineRow): string {
  const name = (s: string) => SIZES[s] ?? s;
  if (size === null) return "unknown";
  return running_size !== null && running_size !== size ? `${name(running_size)}, then ${name(size)}` : name(size);
}

function CloudEnvironments() {
  const machines = useQuery(cloudMachinesQuery);
  const stop = useQuery(cloudStopQuery);
  const running = machines.data?.filter((m) => m.running).length;
  return (
    <>
      <PageHead
        title="Cloud environments"
        lead={machines.data ? `${running} of ${machines.data.length} running.` : "Every cloud environment and whether it runs."}
      />
      {stop.isError ? <Failure error={stop.error} /> : stop.data && <Switch state={stop.data} />}
      {machines.isPending ? (
        <Loading>Loading cloud environments…</Loading>
      ) : machines.isError ? (
        <Failure error={machines.error} />
      ) : machines.data.length === 0 ? (
        <Empty>No cloud environment has been made yet.</Empty>
      ) : (
        <Table label="Cloud environments" columns={["Environment", "Account", "State", "Size", "Hours used this month", "Made", ""]}>
          {machines.data.map((m) => (
            <Machine key={m.label} machine={m} />
          ))}
        </Table>
      )}
    </>
  );
}

/// The switch for everyone: on, with its reason and the way back, or off,
/// with the way to turn it on.
function Switch({ state }: { state: CloudStop }) {
  const stopAll = useStopAll();
  const resume = useResumeAll();
  const [reason, setReason] = useState("");
  const busy = stopAll.isPending || resume.isPending;
  return (
    <div className="banner" data-tone={state.stopped ? "attention" : undefined}>
      {state.stopped ? (
        <>
          <p className="message" data-tone="attention">
            Every cloud environment is stopped{state.reason ? `: ${state.reason}` : "."}
          </p>
          <button
            type="button"
            className="button"
            disabled={busy}
            onClick={() => {
              stopAll.reset();
              resume.mutate();
            }}
          >
            Let them run again
          </button>
        </>
      ) : (
        <>
          <input
            className="input"
            aria-label="Reason for stopping everyone"
            placeholder="Reason (every owner reads it)"
            maxLength={MAX_REASON}
            value={reason}
            onChange={(e) => setReason(e.target.value)}
          />
          <Confirm
            title="Stop every cloud environment?"
            body={<p>Every cloud environment goes to sleep now, with its disk saved, and none wakes until you let them run again. Open turns on them are interrupted.</p>}
            confirmLabel="Stop everyone"
            danger
            disabled={busy}
            onConfirm={() => {
              resume.reset();
              stopAll.mutate(reason.trim() || undefined, { onSuccess: () => setReason("") });
            }}
          >
            Stop everyone
          </Confirm>
        </>
      )}
      <Failure error={stopAll.error ?? resume.error} />
    </div>
  );
}

function Machine({ machine: m }: { machine: CloudMachineRow }) {
  // Per row, so a failure shows in the row it is about and only this row waits.
  const sleep = useSleepMachine();
  return (
    <tr aria-label={m.label}>
      <td>
        <span className="reason">{m.name}</span>
        <div className="mono muted">
          {m.label}
          <Copy value={m.label} label={`Copy the label ${m.label}`} />
        </div>
      </td>
      <td>
        <Link className="request-login" to="/users/$accountId" params={{ accountId: String(m.account_id) }}>
          {m.login || `Account ${m.account_id}`}
        </Link>
      </td>
      <td>
        <span className="cell">
          {m.running ? <Badge tone="success">running</Badge> : <Badge>{m.snapshot ? "asleep" : "not started"}</Badge>}
          {m.stopped !== null && <Badge tone="attention">{why(m.stopped)}</Badge>}
        </span>
      </td>
      <td>{sizeText(m)}</td>
      <td>{duration(m.month_ms)}</td>
      <td className="muted">
        <Time at={m.created_at} />
      </td>
      <td className="actions">
        {m.running && (
          <Confirm
            title={`Put ${m.name} to sleep?`}
            body={<p>It stops now, with its disk saved; an open turn on it is interrupted. Its owner can wake it again: stop the account's cloud environments to keep it down.</p>}
            confirmLabel="Sleep"
            danger
            disabled={sleep.isPending}
            onConfirm={() => sleep.mutate({ label: m.label, accountId: m.account_id })}
          >
            Sleep
          </Confirm>
        )}
        <Failure error={sleep.error} />
      </td>
    </tr>
  );
}
