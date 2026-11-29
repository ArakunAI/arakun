// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { createFileRoute } from "@tanstack/react-router";
import { AccessRequests, validateAccessSearch } from "../components/AccessRequests";

export const Route = createFileRoute("/teams")({
  validateSearch: validateAccessSearch,
  component: TeamsAccess,
});

function TeamsAccess() {
  const status = Route.useSearch({ select: (s) => s.status ?? "pending" });
  return <AccessRequests kind="teams" status={status} />;
}
