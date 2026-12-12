// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { Badge, Copy, Empty, Fact, Loading, PageHead, Section } from "../components/ui";
import { useQuery } from "@tanstack/react-query";
import { createFileRoute, useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { ApiError } from "../api";
import { ActivityList } from "../components/ActivityList";
import { Avatar } from "../components/Avatar";
import { Confirm } from "../components/Confirm";
import { NoticeForm } from "../components/NoticeForm";
import { Shares } from "../components/Shares";
import { Block, Failure, Flags, Hold, Plan, SignOut } from "../components/UserControls";
import { Time } from "../components/Time";
import { githubUrl, parseId } from "../format";
import {
  plansQuery,
  useAddFlag,
  useBlock,
  useCloseSessions,
  useGitHubAccount,
  useRemoveFlag,
  useSetPlan,
  useUnblock,
  userQuery,
} from "../queries";
import type { AccessRequest, NoticeRow, UserDetail } from "../types";

export const Route = createFileRoute("/users/$accountId")({
  component: UserRoute,
});

function UserRoute() {
  const { accountId } = Route.useParams();
  const id = parseId(accountId);
  if (id === null) {
    return (
      <>
        <PageHead title="User" />
        <Failure error={new Error("This is not an account ID.")} />
      </>
    );
  }
  // Keyed, so what was typed for one account never carries over to the next.
  return <User key={id} id={id} />;
}

function Name({ id, login }: { id: number; login: string }) {
  const url = githubUrl(login);
  // An account set up before its first sign-in has no login.
  return url ? (
    <a href={url} rel="noreferrer">
      {login}
    </a>
  ) : (
    <>Account {id}</>
  );
}

function User({ id }: { id: number }) {
  const user = useQuery(userQuery(id));
  if (user.isPending) return <Loading>Loading the account…</Loading>;
  if (user.isError) {
    if (user.error instanceof ApiError && user.error.status === 404) return <Unknown id={id} />;
    return (
      <>
        <PageHead title="User" />
        <Failure error={user.error} />
      </>
    );
  }
  return <Known id={id} detail={user.data} />;
}

/// No account has this ID. The operator may have typed a GitHub ID: the
/// account of that GitHub user can be set up here before its first sign-in,
/// and what is set on it is kept for when it does.
function Unknown({ id }: { id: number }) {
  const setUp = useGitHubAccount();
  const navigate = useNavigate();
  return (
    <>
      <PageHead title={`Account ${id}`} />
      <p className="muted">No account has this ID.</p>
      <p className="muted">If {id} is a GitHub ID, you can set up that person's account before they first sign in.</p>
      <button
        className="button"
        type="button"
        disabled={setUp.isPending}
        onClick={() =>
          setUp.mutate(id, {
            onSuccess: (got) => void navigate({ to: "/users/$accountId", params: { accountId: String(got.account_id) } }),
          })
        }
      >
        Set up the account of GitHub ID {id}
      </button>
      {setUp.isError && <Failure error={setUp.error} />}
    </>
  );
}

function Known({ id, detail }: { id: number; detail: UserDetail }) {
  const { user, sessions, machines, cloud_request, teams_request, artifacts_request, notices } = detail;
  return (
    <>
      <PageHead
        title={
          <>
            <Avatar githubId={user.github_id} size={64} /> <Name id={id} login={user.login} />
          </>
        }
      >
        {user.blocked_at !== null && <Badge tone="error">blocked</Badge>}
        <Badge>{user.plan}</Badge>
      </PageHead>
      <dl className="facts">
        <Fact label="Account ID">
          <span className="mono">{id}</span>
          <Copy value={String(id)} label="Copy the account ID" />
        </Fact>
        <Fact label="GitHub ID">
          {user.github_id === null ? (
            <span className="muted">none</span>
          ) : (
            <>
              <span className="mono">{user.github_id}</span>
              <Copy value={String(user.github_id)} label="Copy the GitHub ID" />
            </>
          )}
        </Fact>
        <Fact label="Email">
          {user.email === null ? (
            <span className="muted">not known</span>
          ) : (
            <>
              {user.email}
              <Copy value={user.email} label="Copy the email" />
            </>
          )}
        </Fact>
        <Fact label="First signed in">
          <Time at={user.created_at} />
        </Fact>
        <Fact label="Last seen">
          <Time at={user.last_seen_at} />
        </Fact>
      </dl>
      <Flags id={id} flags={user.flags} />
      <Plan id={id} plan={user.plan} />
      <Block id={id} blockedAt={user.blocked_at} reason={user.blocked_reason} />

      <Section title="Signed-in devices">
        {sessions.length === 0 ? <Empty>No device is signed in.</Empty> : (
          <ul className="rows">
            {sessions.map((s) => (
              <li key={s.id} className="row">
                <span className="request-login">{s.name}</span>
                <Badge>{s.kind}</Badge>
                {s.machine_label && <Badge>{s.machine_label}</Badge>}
                <span className="muted row-meta">
                  used <Time at={s.last_used_at} /> · ends <Time at={s.expires_at} />
                </span>
              </li>
            ))}
          </ul>
        )}
        <SignOut id={id} />
      </Section>

      <Section title="Machines">
        {machines.length === 0 ? <Empty>No machine is registered.</Empty> : (
          <ul className="rows">
            {machines.map((m) => (
              <li key={m.label} className="row">
                <span className="request-login">{m.name}</span>
                <Badge>{m.kind}</Badge>
                <span className="muted row-meta">
                  {m.label} · seen <Time at={m.last_seen_at} />
                </span>
              </li>
            ))}
          </ul>
        )}
      </Section>

      {/* An account without cloud access has no cloud machines to stop. An older Worker sends no cloud_hold. */}
      {(user.flags.includes("cloud") || detail.cloud_hold != null) && <Hold id={id} hold={detail.cloud_hold ?? null} />}

      {cloud_request && <Request title="Cloud access request" request={cloud_request} />}
      {teams_request && <Request title="Teams access request" request={teams_request} />}
      {artifacts_request && <Request title="Artifact sharing request" request={artifacts_request} />}

      <Section title="Shared artifacts">
        <Shares accountId={id} />
      </Section>

      <Section title="Notices">
        {notices.length === 0 ? <Empty>No notice for this account.</Empty> : (
          <ul className="rows">
            {notices.map((n) => (
              <Notice key={n.id} notice={n} />
            ))}
          </ul>
        )}
        <NoticeForm accountId={id} />
      </Section>

      <Section title="Activity">
        <ActivityList accountId={id} />
      </Section>
    </>
  );
}

function Notice({ notice: n }: { notice: NoticeRow }) {
  return (
    <li className="row">
      <span className="reason">{n.text}</span>
      {n.url !== null && n.url.startsWith("https://") && (
        <a href={n.url} rel="noreferrer">
          {n.url}
        </a>
      )}
      <span className="muted row-meta">
        sent <Time at={n.created_at} />
        {n.expires_at !== null && (
          <>
            {" "}· ends <Time at={n.expires_at} />
          </>
        )}{" "}
        · read by {n.reads}
      </span>
    </li>
  );
}

function Request({ title, request }: { title: string; request: AccessRequest }) {
  return (
    <Section title={title}>
      <p>
        {request.status}, asked <Time at={request.requested_at} />
        {request.decided_by ? ` · by ${request.decided_by}` : ""}
      </p>
      {request.reason ? <p className="reason">{request.reason}</p> : <p className="muted">No reason given</p>}
    </Section>
  );
}
