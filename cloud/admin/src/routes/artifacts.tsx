// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { createFileRoute } from "@tanstack/react-router";
import { AccessRequests, validateAccessSearch } from "../components/AccessRequests";

export const Route = createFileRoute("/artifacts")({
  validateSearch: validateAccessSearch,
  component: ArtifactSharing,
});

/// Who asked to share artifacts by link (artifacts.arakun.dev).
function ArtifactSharing() {
  const status = Route.useSearch({ select: (s) => s.status ?? "pending" });
  return <AccessRequests kind="artifacts" status={status} />;
}
