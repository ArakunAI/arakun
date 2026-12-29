// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { createFileRoute, notFound } from "@tanstack/react-router";
import { useEffect } from "react";
import { SANDBOX, fetchShare } from "../api";
import { Report } from "../components/Report";
import { Wordmark } from "./__root";

export const Route = createFileRoute("/$id")({
  loader: async ({ params }) => {
    const share = await fetchShare(params.id);
    if (!share) throw notFound();
    return share;
  },
  component: Shared,
});

/// A shared artifact: a bar that says what it is and whose page this is not,
/// and the artifact in a frame that fills the rest.
function Shared() {
  const share = Route.useLoaderData();
  useEffect(() => {
    document.title = `${share.title} · Arakun`;
  }, [share.title]);
  const raw = `/raw/${share.id}`;
  return (
    <div className="viewer">
      <header className="bar">
        <Wordmark />
        <h1 className="bar-title">{share.title}</h1>
        {/* The page is a person's, on our domain: say so before anyone trusts it as ours. */}
        <p className="bar-note muted">Made and shared by someone using Arakun</p>
        <a className="bar-link" href={raw} target="_blank" rel="noreferrer">
          Open full page
        </a>
        <Report id={share.id} />
      </header>
      <iframe className="frame" title={share.title} src={raw} sandbox={SANDBOX} referrerPolicy="no-referrer" />
    </div>
  );
}
