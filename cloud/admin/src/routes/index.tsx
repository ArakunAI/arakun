// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The Overview: what waits for an operator's decision, and the last changes.
import { Link, createFileRoute, type LinkProps } from "@tanstack/react-router";
import { ActivityList } from "../components/ActivityList";
import { PageHead, Section } from "../components/ui";
import { LIST_CAP, countText, usePending, type Pending } from "../queries";

export const Route = createFileRoute("/")({
  component: Overview,
});

/// One queue: its screen and what a row in it is called.
const QUEUES: { key: keyof Pending; to: LinkProps["to"]; title: string; one: string; many: string }[] = [
  { key: "cloud", to: "/cloud", title: "Cloud access", one: "request", many: "requests" },
  { key: "teams", to: "/teams", title: "Teams access", one: "request", many: "requests" },
  { key: "artifacts", to: "/artifacts", title: "Artifact sharing", one: "request", many: "requests" },
  { key: "beta", to: "/beta", title: "Phone betas", one: "sign-up", many: "sign-ups" },
  { key: "widgets", to: "/widgets", title: "Widget reports", one: "report", many: "reports" },
  { key: "artifactReports", to: "/artifact-reports", title: "Artifact reports", one: "report", many: "reports" },
];

function Overview() {
  const pending = usePending();
  const counts = QUEUES.map((q) => pending[q.key]);
  const waiting = counts.reduce<number>((sum, n) => sum + (n ?? 0), 0);
  const known = counts.every((n) => n !== null);
  // A list that was cut off makes the sum a lower bound.
  const atLeast = counts.some((n) => n !== null && n >= LIST_CAP);
  return (
    <>
      <PageHead
        title="Overview"
        lead={!known ? "What waits for a decision." : waiting === 0 ? "Nothing waits for a decision." : `${atLeast ? "At least " : ""}${waiting} waiting for a decision.`}
      />
      <ul className="cards" aria-label="Queues">
        {QUEUES.map((q) => {
          const n = pending[q.key];
          return (
            <li key={q.key}>
              <Link to={q.to} className="card" data-waiting={n ? true : undefined} aria-label={q.title}>
                <span className="card-title">{q.title}</span>
                <span className="card-number">{n === null ? "–" : countText(n)}</span>
                <span className="muted">{n === null ? "not loaded" : `${q.one === "report" ? "open" : "pending"} ${n === 1 ? q.one : q.many}`}</span>
              </Link>
            </li>
          );
        })}
      </ul>
      <Section title="Latest changes" actions={<Link to="/activity">All activity</Link>}>
        <ActivityList />
      </Section>
    </>
  );
}
