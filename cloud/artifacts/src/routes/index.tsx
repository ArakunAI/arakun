// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { createFileRoute } from "@tanstack/react-router";
import { Wordmark } from "./__root";

export const Route = createFileRoute("/")({
  component: Front,
});

/// The host by itself. There is no list: a shared artifact is reached only by
/// its link.
function Front() {
  return (
    <main className="main">
      <Wordmark />
      <h1>Shared artifacts</h1>
      <p>An artifact is a page an agent makes in Arakun: a chart, a diagram, a report or a small tool. People share one by sending its link.</p>
      <p className="muted">
        To open an artifact, use the link you were sent. <a href="https://arakun.dev">Get Arakun</a> to make your own.
      </p>
    </main>
  );
}
