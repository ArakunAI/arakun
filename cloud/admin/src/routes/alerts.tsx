// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The Discord alerts: the connected webhook and which alerts it gets.
import { useQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { useState } from "react";
import { Confirm } from "../components/Confirm";
import { Time } from "../components/Time";
import { Failure, Loading, PageHead, Section } from "../components/ui";
import { alertsQuery, useConnectAlerts, useDisconnectAlerts, useSetAlertKind, useTestAlerts } from "../queries";
import type { AlertKind, Alerts as State } from "../types";

export const Route = createFileRoute("/alerts")({
  component: Alerts,
});

const KINDS: { kind: AlertKind; title: string; text: string }[] = [
  { kind: "access", title: "Access requests", text: "Someone asks for cloud access, Teams or artifact sharing." },
  { kind: "beta", title: "Beta sign-ups", text: "Someone signs up for the iOS or Android beta." },
  { kind: "widgets", title: "Widget reports", text: "Someone reports a community widget. One post per version until its reports are decided." },
  {
    kind: "cloud",
    title: "Cloud limits",
    text: "Too many cloud environments are awake, or the month's hours pass the limit. Phones still get these through Pushover.",
  },
  { kind: "reminder", title: "Daily reminder", text: "Once a day, what has waited more than 24 hours. No post when nothing has." },
];

function Alerts() {
  const alerts = useQuery(alertsQuery);
  return (
    <>
      <PageHead title="Alerts" lead="Posts to Discord when something needs an operator." />
      {alerts.isPending ? (
        <Loading>Loading the alerts…</Loading>
      ) : alerts.isError ? (
        <Failure error={alerts.error} />
      ) : (
        <>
          <Section title="Discord channel">
            <Channel state={alerts.data} />
          </Section>
          <Section title="What to post">
            <Kinds state={alerts.data} />
          </Section>
        </>
      )}
    </>
  );
}

function Channel({ state: { webhook, failed } }: { state: State }) {
  const [replacing, setReplacing] = useState(false);
  const test = useTestAlerts();
  const disconnect = useDisconnectAlerts();
  if (webhook === null || replacing) {
    return <Connect onDone={() => setReplacing(false)} onCancel={webhook === null ? undefined : () => setReplacing(false)} />;
  }
  const busy = test.isPending || disconnect.isPending;
  return (
    <div className="banner" data-tone={failed ? "attention" : undefined}>
      {failed ? (
        <p className="message" data-tone="error" role="status">
          <span>
            The last post to {webhook.name} failed <Time at={failed.at} />. {failed.why}
          </span>
        </p>
      ) : (
        <p className="message" data-tone="success">
          Connected to the webhook {webhook.name}
        </p>
      )}
      <button
        type="button"
        className="button"
        disabled={busy}
        onClick={() => {
          disconnect.reset();
          test.mutate(undefined);
        }}
      >
        Send a test
      </button>
      <button type="button" className="button" disabled={busy} onClick={() => setReplacing(true)}>
        Replace
      </button>
      <Confirm
        title="Disconnect Discord?"
        body={<p>No alert is posted there until you connect a webhook again. The webhook itself stays in Discord.</p>}
        confirmLabel="Disconnect"
        danger
        disabled={busy}
        onConfirm={() => {
          test.reset();
          disconnect.mutate();
        }}
      >
        Disconnect
      </Confirm>
      <Failure error={test.error ?? disconnect.error} />
    </div>
  );
}

function Connect({ onDone, onCancel }: { onDone: () => void; onCancel?: () => void }) {
  const connect = useConnectAlerts();
  const [url, setUrl] = useState("");
  return (
    <form
      className="form"
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        connect.mutate(url.trim(), { onSuccess: onDone });
      }}
    >
      <label className="field">
        <span>Webhook URL</span>
        {/* Hidden as a password is: whoever has the URL can post to the channel. */}
        <input
          className="input"
          type="password"
          autoComplete="off"
          placeholder="https://discord.com/api/webhooks/…"
          value={url}
          onChange={(e) => setUrl(e.target.value)}
        />
      </label>
      <span className="muted hint">
        In Discord, open the channel's settings, then Integrations, then Webhooks, and copy the webhook's URL. It is a secret: the panel never shows it again.
      </span>
      <div className="form-actions">
        <button type="submit" className="button primary" disabled={url.trim() === "" || connect.isPending}>
          Connect
        </button>
        {onCancel && (
          <button type="button" className="button" onClick={onCancel}>
            Cancel
          </button>
        )}
        <Failure error={connect.error} />
      </div>
    </form>
  );
}

function Kinds({ state }: { state: State }) {
  const set = useSetAlertKind();
  return (
    <>
      <ul className="rows">
        {KINDS.map(({ kind, title, text }) => (
          <li key={kind}>
            <label className="row">
              <input
                type="checkbox"
                aria-label={title}
                aria-describedby={`alert-${kind}`}
                checked={state.kinds[kind]}
                // One at a time: each save writes the whole choice.
                disabled={set.isPending}
                onChange={(e) => set.mutate({ kind, on: e.target.checked })}
              />
              <span>
                {title}
                <span className="muted hint alert-about" id={`alert-${kind}`}>
                  {text}
                </span>
              </span>
            </label>
          </li>
        ))}
      </ul>
      <Failure error={set.error} />
    </>
  );
}
