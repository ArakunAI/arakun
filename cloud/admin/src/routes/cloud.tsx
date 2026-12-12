// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { createFileRoute } from "@tanstack/react-router";
import { AccessRequests, validateAccessSearch } from "../components/AccessRequests";

export const Route = createFileRoute("/cloud")({
  validateSearch: validateAccessSearch,
  component: CloudAccess,
});

function CloudAccess() {
  const status = Route.useSearch({ select: (s) => s.status ?? "pending" });
  return <AccessRequests kind="cloud" status={status} />;
}
