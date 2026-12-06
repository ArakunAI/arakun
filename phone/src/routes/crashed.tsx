import type { ErrorComponentProps } from "@tanstack/react-router";
import { Failed } from "../components/states";

// A screen threw while it drew. The rest of the page may be fine, but this
// screen is not: say so and offer a fresh start, not a white page. What it
// threw is folded under Details, to copy into a bug report.
export function Crashed({ error }: ErrorComponentProps) {
  const details = error instanceof Error ? [error.message, error.stack].filter(Boolean).join("\n\n") : String(error ?? "");
  return (
    <div className="screen">
      <div className="statusbar" />
      <Failed title="This screen stopped working" why="Reloading the page starts it again." retryLabel="Reload" onRetry={() => location.reload()} details={details} />
    </div>
  );
}
