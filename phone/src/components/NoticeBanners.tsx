import { type Notice, useMarkNoticeRead } from "../../../mobile/src/lib/account";
import { RELAY } from "../../../mobile/src/lib/globals";
import { Icon } from "../lib/icons";
import "./SetupCards.css";

/** The operator's notices for this account, until dismissed. */
export function NoticeBanners({ notices }: { notices: Notice[] }) {
  const read = useMarkNoticeRead();
  // A live region, so a notice that comes while the page is open is read out.
  return (
    <div className="notices" role="status" aria-live="polite">
      {notices.map((n) => (
        <div className="setup" key={String(n.id)}>
          <span className="sicon">
            <Icon name="bell" />
          </span>
          <span className="body">
            <div className="t">{n.text}</div>
            {n.url && RELAY.noticeLink(n.url) ? (
              <div className="s">
                <a href={n.url} target="_blank" rel="noopener">
                  {n.url}
                </a>
              </div>
            ) : null}
          </span>
          <button className="x" aria-label="Dismiss" onClick={() => read.mutate(n.id)}>
            <Icon name="close" />
          </button>
        </div>
      ))}
    </div>
  );
}
