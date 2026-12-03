// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Reports people sent about a widget in the list. An operator pulls the
// version or the whole widget, or leaves it, and marks the report decided.
import { useQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { useState } from "react";
import { Confirm } from "../components/Confirm";
import { Time } from "../components/Time";
import { Badge, Empty, Failure, Loading, PageHead, Tabs } from "../components/ui";
import { useCloseReport, usePullWidget, useUnpullWidget, widgetReportsQuery } from "../queries";
import type { WidgetReport } from "../types";

interface WidgetsSearch {
  /// Open when it is left out.
  status?: "decided";
}

export const Route = createFileRoute("/widgets")({
  validateSearch: (search: Record<string, unknown>): WidgetsSearch => ({ status: search.status === "decided" ? "decided" : undefined }),
  component: WidgetReports,
});

const MAX_REASON = 500;

function WidgetReports() {
  const { status } = Route.useSearch();
  const reports = useQuery(widgetReportsQuery);
  const decided = status === "decided";
  const shown = reports.data?.reports.filter((r) => (r.closed_at !== null) === decided);
  const open = reports.data?.reports.filter((r) => r.closed_at === null).length;
  return (
    <>
      <PageHead title="Widget reports" lead="What people reported about a widget in the list. The newest 200 are shown." />
      <Tabs
        label="Report status"
        items={[
          { label: "Open", to: "/widgets", search: {}, active: !decided, count: open },
          { label: "Decided", to: "/widgets", search: { status: "decided" }, active: decided },
        ]}
      />
      {reports.isPending ? (
        <Loading>Loading reports…</Loading>
      ) : reports.isError ? (
        <Failure error={reports.error} />
      ) : shown!.length === 0 ? (
        <Empty>{decided ? "No report has been decided." : "No report is open."}</Empty>
      ) : (
        <ul className="requests">
          {shown!.map((r) => (
            <Report key={r.id} report={r} />
          ))}
        </ul>
      )}
    </>
  );
}

function Report({ report: r }: { report: WidgetReport }) {
  const pull = usePullWidget();
  const unpull = useUnpullWidget();
  const close = useCloseReport();
  const [why, setWhy] = useState("");
  const busy = pull.isPending || unpull.isPending || close.isPending;
  const reason = why.trim();
  // One error at a time: the one of the call that ran last.
  const reset = () => {
    pull.reset();
    unpull.reset();
    close.reset();
  };
  return (
    <li className="request" aria-label={`${r.widget_id} ${r.version}`}>
      <div className="request-head">
        <span className="request-login">{r.widget_id}</span>
        <Badge>{r.version}</Badge>
        <Badge tone="attention">{r.reason}</Badge>
        {r.version_pulled !== null && <Badge tone="error">version pulled</Badge>}
        {r.widget_pulled !== null && <Badge tone="error">widget pulled</Badge>}
      </div>
      {r.version_pulled !== null && <p className="muted">This version is pulled: {r.version_pulled}</p>}
      {r.widget_pulled !== null && <p className="muted">The widget is pulled: {r.widget_pulled}</p>}
      <p className="muted request-when">
        Reported <Time at={r.created_at} />
        {r.closed_at !== null && (
          <>
            {" "}
            · decided {r.closed_by ? `by ${r.closed_by} ` : ""}
            <Time at={r.closed_at} />
          </>
        )}
      </p>
      <div className="request-actions">
        {(r.version_pulled === null || r.widget_pulled === null) && (
          <input
            className="input"
            aria-label="Reason for pulling"
            placeholder="Reason for pulling (people read it)"
            maxLength={MAX_REASON}
            value={why}
            onChange={(e) => setWhy(e.target.value)}
          />
        )}
        {r.version_pulled === null ? (
          <Confirm
            title={`Pull ${r.widget_id} ${r.version}?`}
            body={<p>This version leaves the list, and people who have it are told why: {reason}</p>}
            confirmLabel="Pull version"
            danger
            disabled={busy || reason === ""}
            onConfirm={() => {
              reset();
              pull.mutate({ id: r.widget_id, version: r.version, reason }, { onSuccess: () => setWhy("") });
            }}
          >
            Pull version
          </Confirm>
        ) : (
          <button
            type="button"
            className="button"
            disabled={busy}
            onClick={() => {
              reset();
              unpull.mutate({ id: r.widget_id, version: r.version });
            }}
          >
            List version again
          </button>
        )}
        {r.widget_pulled === null ? (
          <Confirm
            title={`Pull every version of ${r.widget_id}?`}
            body={<p>The whole widget leaves the list, and people who have it are told why: {reason}</p>}
            confirmLabel="Pull widget"
            danger
            disabled={busy || reason === ""}
            onConfirm={() => {
              reset();
              pull.mutate({ id: r.widget_id, version: null, reason }, { onSuccess: () => setWhy("") });
            }}
          >
            Pull widget
          </Confirm>
        ) : (
          <button
            type="button"
            className="button"
            disabled={busy}
            onClick={() => {
              reset();
              unpull.mutate({ id: r.widget_id, version: null });
            }}
          >
            List widget again
          </button>
        )}
        {r.closed_at === null && (
          <button
            type="button"
            className="button primary"
            disabled={busy}
            onClick={() => {
              reset();
              close.mutate(r.id);
            }}
          >
            Mark decided
          </button>
        )}
        <Failure error={pull.error ?? unpull.error ?? close.error} />
      </div>
    </li>
  );
}
