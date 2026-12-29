// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { Badge, Empty, Failure, Loading, PageHead, Tabs } from "../components/ui";
import { useQuery } from "@tanstack/react-query";
import { Link, createFileRoute } from "@tanstack/react-router";
import { useState } from "react";
import { Confirm } from "../components/Confirm";
import { Time } from "../components/Time";
import { age, githubUrl, platformName } from "../format";
import { betaStoresQuery, signupsQuery, useDecideSignup, useInviteAgain, type SignupStatus } from "../queries";
import type { BetaPlatform, BetaSignup, BetaStores } from "../types";
import { Avatar } from "../components/Avatar";

interface BetaSearch {
  /// Pending when it is left out.
  status?: SignupStatus;
  /// Both when it is left out.
  platform?: BetaPlatform;
}

const TABS: { status: SignupStatus; label: string; empty: string }[] = [
  { status: "pending", label: "Pending", empty: "No sign-ups are pending." },
  { status: "admitted", label: "Admitted", empty: "No one has been admitted." },
  { status: "declined", label: "Declined", empty: "No sign-up has been declined." },
];

const PLATFORMS: { platform: BetaPlatform | undefined; label: string }[] = [
  { platform: undefined, label: "Both" },
  { platform: "ios", label: "iOS" },
  { platform: "android", label: "Android" },
];

/// Where the operator adds a tester, by platform.
const STORE: Record<BetaPlatform, string> = {
  ios: "App Store Connect (TestFlight)",
  android: "Play Console (the testing track's testers)",
};

/// Until the Worker says otherwise, the operator adds testers by hand: that is
/// safe to do with a connected store too.
const BY_HAND: BetaStores = { ios: false, android: false };

/// What admitting does on the platforms shown.
function lead(stores: BetaStores, platform: BetaPlatform | undefined): string {
  const shown: BetaPlatform[] = platform ? [platform] : ["ios", "android"];
  const byHand = shown.filter((p) => !stores[p]);
  if (byHand.length === 0) return "Admit adds them in the store and sends the invite.";
  if (byHand.length === shown.length)
    return "Admitting invites no one. Add the email as a tester in the store first, then admit, so the app tells the person the invite is on its way.";
  const connected = shown.filter((p) => stores[p]);
  return `On ${connected.map(platformName).join()}, Admit adds them in the store and sends the invite. On ${byHand.map(platformName).join()}, add the email as a tester in the store first, then admit.`;
}

export const Route = createFileRoute("/beta")({
  validateSearch: (search: Record<string, unknown>): BetaSearch => ({
    status: search.status === "admitted" || search.status === "declined" ? search.status : undefined,
    platform: search.platform === "ios" || search.platform === "android" ? search.platform : undefined,
  }),
  component: Betas,
});

function Betas() {
  const { status = "pending", platform } = Route.useSearch();
  const tab = TABS.find((t) => t.status === status)!;
  const signups = useQuery(signupsQuery({ status, platform }));
  const stores = useQuery(betaStoresQuery).data ?? BY_HAND;
  const searchFor = (s: SignupStatus, p: BetaPlatform | undefined): BetaSearch => ({
    ...(s === "pending" ? {} : { status: s }),
    ...(p ? { platform: p } : {}),
  });
  return (
    <>
      <PageHead
        title="Phone betas"
        lead={lead(stores, platform)}
      />
      <Tabs
        label="Sign-up status"
        items={TABS.map((t) => ({ label: t.label, to: "/beta", search: searchFor(t.status, platform), active: t.status === status }))}
      />
      <Tabs
        label="Platform"
        items={PLATFORMS.map((p) => ({ label: p.label, to: "/beta", search: searchFor(status, p.platform), active: p.platform === platform }))}
      />
      {signups.isPending ? (
        <Loading>Loading sign-ups…</Loading>
      ) : signups.isError ? (
        <Failure error={signups.error} />
      ) : signups.data.length === 0 ? (
        <Empty>{tab.empty}</Empty>
      ) : (
        <>
          {platform && !stores[platform] && <CopyEmails emails={signups.data.map((s) => s.email)} />}
          <ul className="requests">
            {signups.data.map((s) => (
              <Signup key={`${s.account_id}-${s.platform}`} signup={s} connected={stores[s.platform]} />
            ))}
          </ul>
        </>
      )}
    </>
  );
}

/// The list's emails, one a line, to paste into the store's testers in one go.
function CopyEmails({ emails }: { emails: string[] }) {
  const [done, setDone] = useState<"copied" | "failed" | null>(null);
  return (
    <div className="toolbar">
      <button
        type="button"
        className="button"
        onClick={() => {
          navigator.clipboard.writeText(emails.join("\n")).then(
            () => setDone("copied"),
            () => setDone("failed"),
          );
        }}
      >
        {emails.length === 1 ? "Copy 1 email" : `Copy ${emails.length} emails`}
      </button>
      {done === "copied" && <span className="muted">Copied</span>}
      {done === "failed" && (
        <p className="message" data-tone="error" role="alert">
          The browser did not let the panel copy.
        </p>
      )}
    </div>
  );
}

function Signal({ label, value }: { label: string; value: string | null }) {
  return (
    <div className="signal">
      <dt>{label}</dt>
      <dd>{value ?? <span className="muted">not known</span>}</dd>
    </div>
  );
}

function number(n: number | null): string | null {
  return n === null ? null : String(n);
}

function Signup({ signup: s, connected }: { signup: BetaSignup; connected: boolean }) {
  const decide = useDecideSignup();
  const invite = useInviteAgain();
  const busy = decide.isPending || invite.isPending;
  const { github } = s;
  const url = githubUrl(s.login);
  const name = s.login || `Account ${s.account_id}`;
  const which = platformName(s.platform);
  const act = (decision: "admit" | "decline") => decide.mutate({ accountId: s.account_id, platform: s.platform, decision });
  return (
    <li className="request" aria-label={`${s.login} ${which}`}>
      <div className="request-head">
        <Avatar githubId={s.github_id} size={64} />
        {url ? (
          <a className="request-login" href={url} rel="noreferrer">
            {s.login}
          </a>
        ) : (
          <span className="request-login">{name}</span>
        )}
        <Badge>{which}</Badge>
        {s.blocked && <Badge>blocked</Badge>}
        <Link className="request-account" to="/users/$accountId" params={{ accountId: String(s.account_id) }}>
          Account
        </Link>
      </div>
      <p className="mono">{s.email}</p>
      <dl className="signals">
        <Signal label="GitHub account age" value={github.age_days === null ? null : age(0, github.age_days * 86400)} />
        <Signal label="Public repos" value={number(github.public_repos)} />
        <Signal label="Followers" value={number(github.followers)} />
        <Signal label="Following" value={number(github.following)} />
      </dl>
      <p className="muted request-when">
        Signed up <Time at={s.requested_at} />
        {s.status !== "pending" && s.decided_at !== null && (
          <>
            {" "}
            · {s.status} {s.decided_by ? `by ${s.decided_by} ` : ""}
            <Time at={s.decided_at} />
          </>
        )}
        {s.invited_at !== null && (
          <>
            {" "}
            · invite sent <Time at={s.invited_at} />
          </>
        )}
      </p>
      <div className="request-actions">
        {s.status !== "admitted" && (
          <Confirm
            title={`Admit ${name} to the ${which} beta?`}
            body={
              connected ? (
                <p>
                  This adds <span className="mono">{s.email}</span> as a tester in {STORE[s.platform]} and sends the invite.
                </p>
              ) : (
                <p>
                  Add <span className="mono">{s.email}</span> as a tester in {STORE[s.platform]} first. Admitting only tells the app the invite is
                  on its way.
                </p>
              )
            }
            confirmLabel="Admit"
            disabled={busy}
            onConfirm={() => act("admit")}
          >
            Admit
          </Confirm>
        )}
        {s.status !== "declined" && (
          <Confirm
            title={s.status === "admitted" ? `Remove ${name} from the ${which} beta?` : `Decline ${name}?`}
            body={
              s.status === "admitted" && connected ? (
                <p>
                  This removes <span className="mono">{s.email}</span> from the testers in {STORE[s.platform]}. They can sign up again in 30 days.
                </p>
              ) : s.status === "admitted" ? (
                <p>
                  Remove <span className="mono">{s.email}</span> from the testers in {STORE[s.platform]} too. They can sign up again in 30
                  days.
                </p>
              ) : (
                <p>They can sign up again in 30 days.</p>
              )
            }
            confirmLabel={s.status === "admitted" ? "Remove" : "Decline"}
            danger
            disabled={busy}
            onConfirm={() => act("decline")}
          >
            {s.status === "admitted" ? "Remove" : "Decline"}
          </Confirm>
        )}
        {s.status === "admitted" && connected && (
          <button type="button" className="button" disabled={busy} onClick={() => invite.mutate({ accountId: s.account_id, platform: s.platform })}>
            Send the invite again
          </button>
        )}
        <Failure error={decide.error ?? invite.error ?? (s.invite_error === null ? null : new Error(s.invite_error))} />
      </div>
    </li>
  );
}
