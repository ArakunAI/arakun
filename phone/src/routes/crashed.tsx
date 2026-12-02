import type { ErrorComponentProps } from "@tanstack/react-router";
import "./pair.css";

// A screen threw while it drew. The rest of the page may be fine, but this
// screen is not: say so and offer a fresh start, not a white page.
export function Crashed({ error }: ErrorComponentProps) {
  return (
    <div className="screen">
      <div className="pair" role="alert">
        <img className="mascot" src="mascot.svg" alt="" />
        <h1>Something went wrong</h1>
        <p>This screen stopped working. Reload the page to start it again.</p>
        <button type="button" className="btn" onClick={() => location.reload()}>
          Reload
        </button>
        {error instanceof Error && error.message ? <div className="hint">{error.message}</div> : null}
      </div>
    </div>
  );
}
