// What a session opens besides its words: pictures, tables, drawings and
// artifacts full screen, the changes and settings sheets, and subagents'
// transcripts. The screen gets the entries' handlers and what to draw over
// itself from here.

import { useCallback, useMemo, useState, type ReactNode } from "react";

import { useLink, type Link } from "../../lib/link";
import { answersTo, type ClientMessage, type Session } from "../../lib/model";
import { mode } from "../../lib/start";
import { toast, type TableData } from "../../ui";
import { ChangesPanel, usePanelRoom } from "./ChangesPanel";
import type { Drawing } from "./diagrams";
import type { EntryHandlers } from "./Entry";
import { SessionSheets, type SheetState } from "./Sheets";
import { SubagentView, useSubagents } from "./SubagentView";
import { ArtifactView, drawDiagram, DrawingView, Pic, PicView, TableView, usePics } from "./Views";

type View =
  | { kind: "pic"; src: string; alt: string }
  | { kind: "table"; table: TableData }
  | { kind: "drawing"; d: Drawing }
  | { kind: "artifact"; name: string }
  | null;

// The panel stays as it was left from one session to the next.
let leftOpen = false;

/** The views of session `s` (as the screen shows it, with the list's title and status). `onPanelClosed`: the changes next to it went, and the focus with them. */
export function useOpens(link: Link, s: Session, connected: boolean, onPanelClosed: () => void) {
  const [view, setView] = useState<View>(null);
  const [sheet, setSheet] = useState<SheetState>(null);
  const room = usePanelRoom();
  // "pressed": opened here, so it takes the focus.
  const [panel, setPanel] = useState<false | "left" | "pressed">(leftOpen ? "left" : false);
  const pics = usePics(mode() === "account");
  const send = useCallback((m: ClientMessage) => link.send(m), [link]);
  const agents = useSubagents(link, s.id);
  const artifact = useLink((st) => st.artifact);

  // Tapping a picture opens it over everything, fetched first if need be.
  const showPic = useCallback(
    (url: string, alt: string) =>
      void pics.load(url).then((src) => {
        if (src) setView({ kind: "pic", src, alt });
      }),
    [pics],
  );
  // The computer sends the page as one file; the view shows it once it came.
  // Offline nothing would come: it says so instead of opening.
  const openArtifact = useCallback(
    (name: string) => {
      if (!connected) {
        toast("Not connected. Try again once it reconnects.");
        return;
      }
      setView({ kind: "artifact", name });
      send({ type: "artifact_page", place: s.place, name });
    },
    [send, s.place, connected],
  );
  const showPanel = useCallback((on: boolean) => {
    leftOpen = on;
    setPanel(on ? "pressed" : false);
    if (!on) onPanelClosed();
  }, [onPanelClosed]);
  const onChanges = useCallback(() => (room ? showPanel(true) : setSheet({ kind: "changes" })), [room, showPanel]);
  const onOpen = agents.onOpen;
  const handlers: EntryHandlers = useMemo(
    () => ({
      renderPic: (url, alt) => <Pic store={pics} url={url} alt={alt} />,
      onPic: showPic,
      onTable: (table) => setView({ kind: "table", table }),
      onDiagram: (lang, code) => drawDiagram(lang, code, (d) => setView({ kind: "drawing", d })),
      onArtifact: openArtifact,
      onSubagent: onOpen,
      onChanges,
    }),
    [pics, showPic, openArtifact, onOpen, onChanges],
  );

  const close = () => setView(null);
  let viewNode: ReactNode = null;
  if (view?.kind === "pic") viewNode = <PicView src={view.src} alt={view.alt} onClose={close} />;
  else if (view?.kind === "table") viewNode = <TableView table={view.table} onClose={close} />;
  else if (view?.kind === "drawing") viewNode = <DrawingView d={view.d} onClose={close} />;
  else if (view?.kind === "artifact") {
    const page = artifact?.place === s.place && artifact.name === view.name ? artifact : null;
    viewNode = <ArtifactView name={view.name} page={page} onClose={close} />;
  }

  const opened = agents.open;
  const layer = (
    <>
      <SessionSheets sheet={sheet} session={s} send={send} open={setSheet} />
      {opened ? (
        <SubagentView
          agent={s.agent}
          subagent={agents.list.find((a) => answersTo(a, opened.id))}
          transcript={opened}
          handlers={handlers}
          inOpen={agents.inOpen}
          loadingOlder={agents.loadingOlder}
          onLoadOlder={agents.loadOlder}
          onBack={agents.back}
        />
      ) : null}
      {viewNode}
    </>
  );

  const open = room && !!panel;
  // The header's button closes what it opened.
  const header: EntryHandlers = { ...handlers, onChanges: () => (open ? showPanel(false) : onChanges()) };
  const beside = open ? <ChangesPanel session={s} send={send} focus={panel === "pressed"} onClose={() => showPanel(false)} /> : null;

  return { header, changesOpen: room ? open : undefined, beside, handlers, subagents: agents.list, inSession: agents.inSession, openSettings: () => setSheet({ kind: "settings" }), layer };
}
