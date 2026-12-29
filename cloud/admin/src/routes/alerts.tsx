// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The Discord alerts: where they go, which are posted, and which Discord
// accounts are operators'.
import { useQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { useEffect, useRef, useState } from "react";
import { Confirm } from "../components/Confirm";
import { Time } from "../components/Time";
import { Failure, Loading, PageHead, Section } from "../components/ui";
import {
  alertsQuery,
  meQuery,
  useConnectAlerts,
  useDisconnectAlerts,
  useFinishDiscordLink,
  useRemoveDiscordOperator,
  useSetAlertKind,
  useStartDiscordLink,
  useTestAlerts,
} from "../queries";
import type { AlertKind, Alerts as State } from "../types";

/// What Discord adds to the address when it sends an operator back.
interface AlertsSearch {
  code?: string;
  state?: string;
}

export const Route = createFileRoute("/alerts")({
  validateSearch: (search: Record<string, unknown>): AlertsSearch => ({
    code: typeof search.code === "string" ? search.code : undefined,
    state: typeof search.state === "string" ? search.state : undefined,
  }),
  component: Alerts,
});

const KINDS: { kind: AlertKind; title: string; text: string }[] = [
  { kind: "access", title: "Access requests", text: "Someone asks for cloud access, Teams or artifact sharing." },
  { kind: "beta", title: "Beta sign-ups", text: "Someone signs up for the iOS or Android beta." },
  { kind: "widgets", title: "Widget reports", text: "Someone reports a community widget. One post per version until its reports are decided." },
  { kind: "artifacts", title: "Artifact reports", text: "Someone reports a shared artifact. One post per artifact until its reports are decided." },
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
          {(alerts.data.bot || alerts.data.operators.length > 0) && (
            <Section title="Who can decide in Discord">
              <Operators state={alerts.data} />
            </Section>
          )}
          <Section title="What to post">
            <Kinds state={alerts.data} />
          </Section>
        </>
      )}
    </>
  );
}

function Channel({ state: { channel, webhook, failed, bot } }: { state: State }) {
  const [replacing, setReplacing] = useState(false);
  const test = useTestAlerts();
  const disconnect = useDisconnectAlerts();
  const name = channel ? `#${channel.name}` : webhook?.name;
  if (name === undefined || replacing) {
    const onCancel = name === undefined ? undefined : () => setReplacing(false);
    return <Connect bot={bot} onDone={() => setReplacing(false)} onCancel={onCancel} />;
  }
  const busy = test.isPending || disconnect.isPending;
  return (
    <div className="banner" data-tone={failed ? "attention" : undefined}>
      {failed ? (
        <p className="message" data-tone="error" role="status">
          <span>
            The last post to {name} failed <Time at={failed.at} />. {failed.why}
          </span>
        </p>
      ) : (
        <p className="message" data-tone="success">
          {channel ? `The Arakun bot posts in ${name}` : `Connected to the webhook ${name}`}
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
        {channel ? "Change channel" : bot ? "Use the bot" : "Replace"}
      </button>
      <Confirm
        title="Disconnect Discord?"
        body={<p>No alert is posted there until you connect Discord again. {channel ? "The bot stays in your server." : "The webhook itself stays in Discord."}</p>}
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

/// Connects a channel to the bot, or a webhook when no bot is set up.
function Connect({ bot, onDone, onCancel }: { bot: State["bot"]; onDone: () => void; onCancel?: () => void }) {
  const connect = useConnectAlerts();
  const [given, setGiven] = useState("");
  const text = given.trim();
  return (
    <form
      className="form"
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        connect.mutate(bot ? { channel: text } : { url: text }, { onSuccess: onDone });
      }}
    >
      <label className="field">
        <span>{bot ? "Channel link" : "Webhook URL"}</span>
        {/* A webhook's URL is hidden as a password is: whoever has it can post to the channel. */}
        <input
          className="input"
          type={bot ? "text" : "password"}
          autoComplete="off"
          placeholder={bot ? "https://discord.com/channels/…" : "https://discord.com/api/webhooks/…"}
          value={given}
          onChange={(e) => setGiven(e.target.value)}
        />
      </label>
      {bot ? (
        <span className="muted hint">
          <a href={bot.invite} target="_blank" rel="noreferrer">
            Add the Arakun bot to your server
          </a>{" "}
          first. Then right-click the channel in Discord, choose Copy Link and paste it here.
        </span>
      ) : (
        <span className="muted hint">
          In Discord, open the channel's settings, then Integrations, then Webhooks, and copy the webhook's URL. It is a secret: the panel never shows it again.
        </span>
      )}
      <div className="form-actions">
        <button type="submit" className="button primary" disabled={text === "" || connect.isPending}>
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

function Operators({ state: { operators, bot } }: { state: State }) {
  const me = useQuery(meQuery);
  const { code, state } = Route.useSearch();
  const navigate = Route.useNavigate();
  const start = useStartDiscordLink();
  const finish = useFinishDiscordLink();
  const remove = useRemoveDiscordOperator();
  // Discord's code works once, and React runs an effect twice in development.
  const used = useRef<string>(undefined);
  const { mutate } = finish;
  useEffect(() => {
    if (!code || !state || used.current === code) return;
    used.current = code;
    mutate({ code, state });
    void navigate({ search: {}, replace: true });
  }, [code, state, mutate, navigate]);
  const mine = operators.some((o) => o.email === me.data?.email);
  const busy = start.isPending || finish.isPending || remove.isPending;
  return (
    <>
      <p className="muted">
        Operators who linked their Discord account. Anyone else who presses a button on an alert is told they can't. Remove someone here when they stop being an operator: their Discord account does not follow the panel's sign-in.
      </p>
      {operators.length > 0 && (
        <ul className="rows">
          {operators.map((o) => (
            <li key={o.discord_id} className="row">
              <span className="row-main">
                {o.name}
                <span className="muted hint alert-about">
                  {o.email}, linked <Time at={o.linked_at} />
                </span>
              </span>
              <Confirm
                title={`Remove ${o.name}?`}
                body={<p>{o.email} can link a Discord account again from this page.</p>}
                confirmLabel="Remove"
                danger
                disabled={busy}
                onConfirm={() => remove.mutate(o.discord_id)}
              >
                Remove
              </Confirm>
            </li>
          ))}
        </ul>
      )}
      <div className="form-actions">
        {bot && (
          <button
            type="button"
            className="button"
            disabled={busy}
            onClick={() => {
              finish.reset();
              remove.reset();
              start.mutate();
            }}
          >
            {mine ? "Link a different Discord account" : "Link my Discord account"}
          </button>
        )}
        <Failure error={start.error ?? finish.error ?? remove.error} />
      </div>
    </>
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
