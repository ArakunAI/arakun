// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { createFileRoute } from "@tanstack/react-router";
import { Shares } from "../components/Shares";
import { PageHead } from "../components/ui";

export const Route = createFileRoute("/shares")({
  component: SharedArtifacts,
});

function SharedArtifacts() {
  return (
    <>
      <PageHead title="Shared artifacts" lead="Every artifact with a public link, newest first." />
      <Shares />
    </>
  );
}
