// What holding a row of a session list opens: pin it to the top, mute its
// notices, archive it. A pin is kept on this phone; the other two are the
// computer's.
import { setPinned, useListPrefs } from "../lib/listPrefs";
import { useLink, type Link } from "../lib/link";
import type { InboxSession } from "../lib/model";
import { setMuted, useCanMute, useMuted } from "../lib/mute";
import { feel, Group, Row, Sheet, toast } from "../ui";

/** Archives `s` on the computer, or brings it back. */
export function archive(link: Link, s: InboxSession, on: boolean): void {
  link.send({ type: on ? "archive_sessions" : "restore_sessions", place: s.place, ids: [s.id] });
}

export interface RowSheetProps {
  /** The session held; none closes the sheet. */
  s: InboxSession | null;
  link: Link | null;
  onClose: () => void;
}

export function RowSheet({ s, link, onClose }: RowSheetProps) {
  const host = useLink((st) => st.host);
  const connected = useLink((st) => st.connected);
  // The app on a computer archives in its own window only.
  const archives = useLink((st) => st.archives);
  const pinned = (useListPrefs(host).pins ?? []).includes(s?.id ?? "");
  const muted = useMuted().includes(s?.id ?? "");
  const canMute = useCanMute();
  const then = (act: () => void) => () => {
    onClose();
    act();
  };
  return (
    <Sheet open={!!s} title={s?.title || "Untitled session"} onClose={onClose}>
      {s ? (
        <Group>
          {s.settled ? null : (
            <Row
              icon={pinned ? "pin-off" : "pin"}
              title={pinned ? "Unpin" : "Pin to the top"}
              detail={pinned ? undefined : "On this phone"}
              onPress={then(() => {
                feel("light");
                setPinned(host, s.id, !pinned);
              })}
            />
          )}
          {canMute && link && !s.settled ? (
            <Row
              icon={muted ? "notification01" : "notification-off01"}
              title={muted ? "Unmute notifications" : "Mute notifications"}
              disabled={!connected}
              onPress={then(() => void setMuted(link, s.id, !muted))}
            />
          ) : null}
          {archives && link && s.place ? (
            s.settled ? (
              <Row icon="archive02" title="Restore" detail="Back into the list" disabled={!connected} onPress={then(() => archive(link, s, false))} />
            ) : (
              <Row
                icon="archive02"
                title="Archive"
                detail={s.status === "working" ? "Stop it first: it is working" : "Leaves the list, here and on the computer"}
                disabled={!connected || s.status === "working"}
                onPress={then(() => {
                  archive(link, s, true);
                  setPinned(host, s.id, false);
                  toast("Archived", { label: "Undo", onPress: () => archive(link, s, false) });
                })}
              />
            )
          ) : null}
        </Group>
      ) : null}
    </Sheet>
  );
}
