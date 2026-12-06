// A page's header as docs/design.md "Page header" has it: the title, an
// optional line under it, the actions on the right. On a phone a page opens
// over the list, so it starts with Back.

import { useNavigate, useRouter } from "@tanstack/react-router";
import { type ReactNode, useCallback, useContext } from "react";
import { Icon } from "../lib/icons";
import { LinkContext } from "../../../mobile/src/lib/link";
import { useWidth } from "../lib/useWidth";

/** Back where the phone came from, or the list when it came straight here. */
export function useBack() {
  const router = useRouter();
  const navigate = useNavigate();
  return useCallback(() => {
    if (router.history.canGoBack()) router.history.back();
    else void navigate({ to: "/inbox" });
  }, [router, navigate]);
}

export function PageHeader({ title, sub, children }: { title: string; sub?: ReactNode; children?: ReactNode }) {
  const back = useBack();
  // Next to the rail or the sidebar, or with no computer to go back to, there is no list under the page.
  const over = useWidth() === "phone" && !!useContext(LinkContext);
  return (
    <div className="hdr">
      {over ? (
        <button type="button" className="iconbtn" aria-label="Back" onClick={back}>
          <Icon name="back" />
        </button>
      ) : null}
      <div className="grow">
        <h1>{title}</h1>
        {sub ? <div className="sub">{sub}</div> : null}
      </div>
      {children}
    </div>
  );
}
