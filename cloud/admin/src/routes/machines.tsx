// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { Badge, Copy, Empty, Failure, Loading, PageHead, Table } from "../components/ui";
import { useQuery } from "@tanstack/react-query";
import { Link, createFileRoute } from "@tanstack/react-router";
import { useCallback } from "react";
import { Time } from "../components/Time";
import { machinesQuery } from "../queries";
import type { MachineRow } from "../types";
import { useSearchBox } from "../useSearchBox";

interface MachinesSearch {
  q?: string;
}

export const Route = createFileRoute("/machines")({
  validateSearch: (search: Record<string, unknown>): MachinesSearch => {
    const q = search.q;
    if (typeof q === "number" && Number.isSafeInteger(q)) return { q: String(q) };
    return { q: typeof q === "string" && q !== "" ? q : undefined };
  },
  component: Machines,
});

function matches(m: MachineRow, needle: string): boolean {
  return [m.login, m.name, m.label].some((field) => field.toLowerCase().includes(needle));
}

function Machines() {
  const { q } = Route.useSearch();
  const navigate = Route.useNavigate();
  const [typed, setTyped] = useSearchBox(
    q,
    useCallback((value) => void navigate({ search: { q: value }, replace: true }), [navigate]),
  );
  const machines = useQuery(machinesQuery);
  const needle = q?.toLowerCase();
  const shown = machines.data?.filter((m) => needle === undefined || matches(m, needle));
  return (
    <>
      <PageHead title="Machines" lead="Every computer registered with the relay." />
      <div className="toolbar">
        <input
          className="input"
          type="search"
          aria-label="Filter machines"
          placeholder="Filter by login, name or label"
          value={typed}
          onChange={(e) => setTyped(e.target.value)}
        />
      </div>
      {machines.isPending ? (
        <Loading>Loading machines…</Loading>
      ) : machines.isError ? (
        <Failure error={machines.error} />
      ) : shown!.length === 0 ? (
        <Empty>{q === undefined ? "No machine has registered yet." : "No machine matches."}</Empty>
      ) : (
        <Table label="Machines" columns={["Machine", "Kind", "Account", "Label", "Registered", "Last seen"]}>
          {shown!.map((m) => (
            <tr key={m.label} aria-label={m.label}>
              <td className="reason">{m.name}</td>
              <td>
                <Badge>{m.kind}</Badge>
              </td>
              <td>
                <Link className="request-login" to="/users/$accountId" params={{ accountId: String(m.account_id) }}>
                  {m.login || `Account ${m.account_id}`}
                </Link>
              </td>
              <td className="mono">
                {m.label}
                <Copy value={m.label} label={`Copy the label ${m.label}`} />
              </td>
              <td className="muted">
                <Time at={m.created_at} />
              </td>
              <td className="muted">
                <Time at={m.last_seen_at} />
              </td>
            </tr>
          ))}
        </Table>
      )}
    </>
  );
}
