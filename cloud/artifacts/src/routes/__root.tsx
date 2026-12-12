// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { Outlet, createRootRoute, useRouter, type ErrorComponentProps } from "@tanstack/react-router";

export const Route = createRootRoute({
  component: Outlet,
  errorComponent: Failed,
  notFoundComponent: NotFound,
});

/// Arakun's name, linked to its site: where a visitor learns what made the page.
export function Wordmark() {
  return (
    <a className="wordmark" href="https://arakun.dev" rel="noreferrer">
      Arakun
    </a>
  );
}

function Failed({ error }: ErrorComponentProps) {
  const router = useRouter();
  return (
    <main className="main">
      <Wordmark />
      <h1>The page did not load</h1>
      <p role="alert">{error instanceof Error ? error.message : String(error)}</p>
      <button type="button" onClick={() => void router.invalidate()}>
        Try again
      </button>
    </main>
  );
}

/// A link that shows nothing: a wrong address, or a share that was removed.
export function NotFound() {
  return (
    <main className="main">
      <Wordmark />
      <h1>Nothing is shared at this link</h1>
      <p className="muted">The link may be incomplete, or the person who shared the artifact removed it.</p>
    </main>
  );
}
