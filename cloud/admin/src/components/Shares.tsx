// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Shared artifacts, all of them or one account's, with Remove: how a page
// that should not be on our domain comes down.
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { Confirm } from "./Confirm";
import { Time } from "./Time";
import { Empty, Failure, Loading, Table } from "./ui";
import { bytes } from "../format";
import { sharesQuery, useRemoveShare } from "../queries";
import type { ShareRow } from "../types";

export function Shares({ accountId }: { accountId?: number }) {
  const shares = useQuery(sharesQuery(accountId));
  if (shares.isPending) return <Loading>Loading shared artifacts…</Loading>;
  if (shares.isError) return <Failure error={shares.error} />;
  if (shares.data.length === 0) {
    return <Empty>{accountId === undefined ? "Nobody has shared an artifact yet." : "This account shares no artifact."}</Empty>;
  }
  const columns = accountId === undefined ? ["Artifact", "Account", "Size", "Shared", ""] : ["Artifact", "Size", "Shared", ""];
  return (
    <Table label="Shared artifacts" columns={columns}>
      {shares.data.map((s) => (
        <Share key={s.id} share={s} withAccount={accountId === undefined} />
      ))}
    </Table>
  );
}

function Share({ share: s, withAccount }: { share: ShareRow; withAccount: boolean }) {
  // Per row, so a failure shows in the row it is about and only this row waits.
  const remove = useRemoveShare();
  const title = s.title || "Untitled";
  return (
    <tr aria-label={title}>
      <td>
        {/* The page is a stranger's: open it apart from the panel, and tell it nothing about where the click came from. */}
        {s.url.startsWith("https://") ? (
          <a href={s.url} target="_blank" rel="noreferrer noopener">
            {title}
          </a>
        ) : (
          <span className="reason">{title}</span>
        )}
      </td>
      {withAccount && (
        <td>
          <Link className="request-login" to="/users/$accountId" params={{ accountId: String(s.account_id) }}>
            {s.login || `Account ${s.account_id}`}
          </Link>
        </td>
      )}
      <td>{bytes(s.size)}</td>
      <td className="muted">
        <Time at={s.created_at} />
      </td>
      <td className="actions">
        <Confirm
          title={`Remove ${title}?`}
          body={<p>Its link stops working for everyone. The account can share again: take its artifacts flag away or block it to stop that.</p>}
          confirmLabel="Remove"
          danger
          disabled={remove.isPending}
          onConfirm={() => remove.mutate(s.id)}
        >
          Remove
        </Confirm>
        <Failure error={remove.error} />
      </td>
    </tr>
  );
}
