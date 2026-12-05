// The account's shared artifacts on the Computers screen: open one, hand its
// link on, or stop sharing it. Hidden while there are none, which is most
// accounts: sharing is asked for in Arakun on the computer.

import { type Share, sendLink, shareLine, stopQuestion, useShares, useStopSharing } from "../../../mobile/src/lib/artifacts";
import { Icon } from "../lib/icons";
import { toast } from "../../../mobile/src/lib/toast";
import "./SharedArtifacts.css";

function ShareRow({ share }: { share: Share }) {
  const stop = useStopSharing();
  const busy = stop.isPending;
  const send = async () => {
    try {
      if ((await sendLink(share)) === "copied") toast("Link copied");
    } catch {
      toast("Could not copy the link");
    }
  };
  const askStop = () => {
    if (confirm(stopQuestion(share.title))) stop.mutate(share);
  };
  return (
    <div className="prow share-row">
      <span className="ricon">
        <Icon name="layers" size={20} />
      </span>
      <span className="rbody">
        <span className="rt">{share.title}</span>
        <span className="rs">{shareLine(share)}</span>
        {stop.isError ? <span className="share-err">{stop.error.message}</span> : null}
        <span className="share-buttons">
          {/* A new tab: the artifact is a page of its own, on another host. */}
          <a className="btn outline small" href={share.url} target="_blank" rel="noreferrer">
            Open
          </a>
          <button className="btn outline small" aria-label={`Send the link to ${share.title}`} onClick={() => void send()}>
            {typeof navigator.share === "function" ? "Send link" : "Copy link"}
          </button>
          <button className="btn ghost small" disabled={busy} aria-label={`Stop sharing ${share.title}`} onClick={askStop}>
            {busy ? "Stopping…" : "Stop sharing"}
          </button>
        </span>
      </span>
    </div>
  );
}

/** The group, on the account host once signed in. */
export function SharedArtifacts() {
  const shares = useShares(true);
  if (!shares.data?.length) return null;
  return (
    <section className="group">
      <div className="glabel">Shared artifacts</div>
      <div className="gbox">
        {shares.data.map((s) => (
          <ShareRow key={s.id} share={s} />
        ))}
      </div>
      <div className="share-note">Anyone with a link can open its artifact. Share one from the Artifacts tab in Arakun on your computer.</div>
    </section>
  );
}
