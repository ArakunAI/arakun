// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Shared artifacts someone reported, one card each. An operator removes the
// artifact or leaves it, which decides its reports. The panel lists no other
// shared artifact: a link is for whoever it was sent to.
import { useQuery } from "@tanstack/react-query";
import { Link, createFileRoute } from "@tanstack/react-router";
import { Confirm } from "../components/Confirm";
import { Time } from "../components/Time";
import { Badge, Empty, Failure, Loading, PageHead, Tabs } from "../components/ui";
import { artifactReportsQuery, useCloseArtifactReports, useRemoveShare } from "../queries";
import type { ArtifactReport } from "../types";

interface ReportsSearch {
  /// Open when it is left out.
  status?: "decided";
}

export const Route = createFileRoute("/artifact-reports")({
  validateSearch: (search: Record<string, unknown>): ReportsSearch => ({ status: search.status === "decided" ? "decided" : undefined }),
  component: ArtifactReports,
});

function ArtifactReports() {
  const { status } = Route.useSearch();
  const reports = useQuery(artifactReportsQuery);
  const decided = status === "decided";
  const shown = byArtifact(reports.data?.reports.filter((r) => (r.closed_at !== null) === decided) ?? []);
  return (
    <>
      <PageHead title="Artifact reports" lead="Shared artifacts that someone reported. The newest 200 reports are shown." />
      <Tabs
        label="Report status"
        items={[
          { label: "Open", to: "/artifact-reports", search: {}, active: !decided, count: reports.data?.open },
          { label: "Decided", to: "/artifact-reports", search: { status: "decided" }, active: decided },
        ]}
      />
      {reports.isPending ? (
        <Loading>Loading reports…</Loading>
      ) : reports.isError ? (
        <Failure error={reports.error} />
      ) : shown.length === 0 ? (
        <Empty>{decided ? "No report has been decided." : "No report is open."}</Empty>
      ) : (
        <ul className="requests">
          {shown.map((of) => (
            <Reported key={of[0].share_id} reports={of} />
          ))}
        </ul>
      )}
    </>
  );
}

type Group = [ArtifactReport, ...ArtifactReport[]];

/// The reports of each artifact together, in the order of its newest one.
function byArtifact(reports: ArtifactReport[]): Group[] {
  const groups = new Map<string, Group>();
  for (const r of reports) {
    const group = groups.get(r.share_id);
    if (group) group.push(r);
    else groups.set(r.share_id, [r]);
  }
  return [...groups.values()];
}

function Reported({ reports }: { reports: Group }) {
  const remove = useRemoveShare();
  const close = useCloseArtifactReports();
  const busy = remove.isPending || close.isPending;
  const [{ share_id, url, account_id, login, closed_at, title }] = reports;
  return (
    <li className="request" aria-label={title}>
      <div className="request-head">
        {/* The page is a stranger's: open it apart from the panel, and tell it nothing about where the click came from. */}
        {url.startsWith("https://") ? (
          <a href={url} target="_blank" rel="noreferrer noopener">
            {title}
          </a>
        ) : (
          <span>{title}</span>
        )}
        <span className="muted request-account">
          Shared by{" "}
          <Link to="/users/$accountId" params={{ accountId: String(account_id) }}>
            {login || `Account ${account_id}`}
          </Link>
        </span>
      </div>
      <ul className="rows">
        {reports.map((r) => (
          <li key={r.id} className="row">
            <Badge tone="attention">{r.reason}</Badge>
            {r.note && <span className="reason">{r.note}</span>}
            <span className="muted row-meta">
              reported <Time at={r.created_at} />
              {r.closed_at !== null && (
                <>
                  {" "}
                  · decided {r.closed_by ? `by ${r.closed_by} ` : ""}
                  <Time at={r.closed_at} />
                </>
              )}
            </span>
          </li>
        ))}
      </ul>
      <div className="request-actions">
        <Confirm
          title={`Remove ${title}?`}
          body={<p>Its link stops working for everyone, and its reports go with it. The account can share again: take its artifacts flag away or block it to stop that.</p>}
          confirmLabel="Remove artifact"
          danger
          disabled={busy}
          onConfirm={() => {
            close.reset();
            remove.mutate(share_id);
          }}
        >
          Remove artifact
        </Confirm>
        {closed_at === null && (
          <button
            type="button"
            className="button primary"
            disabled={busy}
            onClick={() => {
              remove.reset();
              close.mutate(share_id);
            }}
          >
            Mark decided
          </button>
        )}
        <Failure error={remove.error ?? close.error} />
      </div>
    </li>
  );
}
