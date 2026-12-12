// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The parts every screen is built from: the page head, tabs, a table, badges,
// the three states of a list (loading, failed, empty) and a copy button. A
// screen lays these out and writes no CSS of its own.

import { Link, type LinkProps } from "@tanstack/react-router";
import type { ReactNode } from "react";
import { toast } from "./Toasts";

/// A screen's title, the sentence under it and its actions on the right.
export function PageHead({ title, lead, children }: { title: ReactNode; lead?: ReactNode; children?: ReactNode }) {
  return (
    <header className="page-head">
      <div className="page-title">
        <h1>{title}</h1>
        {lead && <p className="muted">{lead}</p>}
      </div>
      {children && <div className="page-actions">{children}</div>}
    </header>
  );
}

/// A titled part of a screen, with its actions on the right of the title.
export function Section({ title, actions, children }: { title: string; actions?: ReactNode; children: ReactNode }) {
  return (
    <section className="section">
      <div className="section-head">
        <h2>{title}</h2>
        {actions}
      </div>
      {children}
    </section>
  );
}

export type Tone = "neutral" | "success" | "attention" | "error" | "accent";

/// A short word about a row's state. The colour never stands alone: the word
/// says it too.
export function Badge({ tone = "neutral", children }: { tone?: Tone; children: ReactNode }) {
  return (
    <span className="badge" data-tone={tone === "neutral" ? undefined : tone}>
      {children}
    </span>
  );
}

export interface TabItem {
  label: string;
  to: LinkProps["to"];
  search: object;
  active: boolean;
  /// How many rows wait behind it, shown when it is not zero.
  count?: number;
}

/// Tabs that are links, so the chosen one is in the URL.
export function Tabs({ label, items }: { label: string; items: TabItem[] }) {
  return (
    <nav className="tabs" aria-label={label}>
      {items.map((t) => (
        <Link
          key={t.label}
          to={t.to}
          // The route checks its own search; a tab only passes on what the screen built.
          search={t.search as never}
          className="tab"
          // The default tab has no search param, so the caller says which is active.
          data-active={t.active || undefined}
          aria-current={t.active ? "page" : undefined}
        >
          {t.label}
          {t.count ? <span className="count">{t.count}</span> : null}
        </Link>
      ))}
    </nav>
  );
}

/// A table with a header that stays in view. The caller writes the rows, each
/// a <tr> with an aria-label that names it.
export function Table({ label, columns, children }: { label: string; columns: string[]; children: ReactNode }) {
  return (
    <div className="table-wrap">
      <table className="table" aria-label={label}>
        <thead>
          <tr>
            {columns.map((c) => (
              <th key={c} scope="col">
                {c}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>{children}</tbody>
      </table>
    </div>
  );
}

export function Loading({ children }: { children: ReactNode }) {
  return (
    <p className="state muted" data-state="loading">
      {children}
    </p>
  );
}

/// What a list says when it has nothing to show, and what to do about it.
export function Empty({ children, hint }: { children: ReactNode; hint?: ReactNode }) {
  return (
    <div className="state" data-state="empty">
      <p className="muted">{children}</p>
      {hint && <p className="muted hint">{hint}</p>}
    </div>
  );
}

/// The server's error text for a failed call, next to the control that made it.
export function Failure({ error }: { error: Error | null }) {
  return error ? (
    <p className="message" data-tone="error" role="alert">
      {error.message}
    </p>
  ) : null;
}

/// A value an operator pastes elsewhere (an ID, a label, an email), with a
/// button that copies it.
export function Copy({ value, label }: { value: string; label: string }) {
  return (
    <button
      type="button"
      className="copy"
      aria-label={label}
      title={label}
      onClick={() => {
        navigator.clipboard.writeText(value).then(
          () => toast(`Copied ${value}`),
          () => toast("The browser did not let the panel copy.", "error"),
        );
      }}
    >
      Copy
    </button>
  );
}

/// A label and its value, for the facts at the top of a page.
export function Fact({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="fact">
      <dt>{label}</dt>
      <dd>{children}</dd>
    </div>
  );
}
