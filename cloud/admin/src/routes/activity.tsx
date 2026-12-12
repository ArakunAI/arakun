// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { PageHead } from "../components/ui";
import { createFileRoute } from "@tanstack/react-router";
import { ActivityList } from "../components/ActivityList";

export const Route = createFileRoute("/activity")({
  component: Activity,
});

function Activity() {
  return (
    <>
      <PageHead title="Activity" lead="Every change an operator made, newest first." />
      <ActivityList />
    </>
  );
}
