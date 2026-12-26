// The history of the session's folder, under the files it changed: one row
// per turn, commit, edit and undo, newest first, as the computer keeps it.
// Undo takes an entry back there; the row it makes can be undone too.
import { useEffect, useRef } from "react";
import { View } from "react-native";

import { entryDetail, entryTitle, undoneText } from "../../lib/history";
import { useLink } from "../../lib/link";
import type { ClientMessage, Session } from "../../lib/model";
import { useTheme } from "../../theme";
import { ask, Button, Group, Row, Text } from "../../ui";

export interface HistoryProps {
  session: Session;
  send: (m: ClientMessage) => void;
}

export function History({ session: s, send }: HistoryProps) {
  const theme = useTheme();
  const history = useLink((st) => st.history);
  const mine = history?.place === s.place ? history : null;
  // Asked for when it shows, when the session changed more files, and when an undo came back.
  const changes = JSON.stringify(s.changes ?? null);
  const undone = mine?.undo?.done ? mine.undo.ask : 0;
  const asked = useRef("");
  useEffect(() => {
    const key = `${s.place}:${changes}:${undone}`;
    if (!s.place || key === asked.current) return;
    asked.current = key;
    send({ type: "history", place: s.place });
  }, [s.place, changes, undone, send]);

  const page = mine?.page;
  // Nothing to say until the computer answers; an older one says why not.
  if (!mine || (!page && !mine.error)) return null;
  const undo = mine.undo;
  const busy = !!undo && !undo.done && !undo.error;
  const ended = undo?.done ? undoneText(undo.done) : undo?.error ? { text: undo.error, failed: true } : null;
  const waits = (page?.turns_open ?? 0) > 0;
  const confirm = (n: number, title: string) =>
    ask("Undo this?", `${title}. Its files go back to how they were before it, and the branch if it moved.`, [
      { text: "Cancel", style: "cancel" },
      { text: "Undo", style: "destructive", onPress: () => send({ type: "undo", n }) },
    ]);
  return (
    <View style={{ gap: theme.space.md }}>
      {ended ? (
        <Text variant="callout" tone={ended.failed ? "error" : "textSubtle"} accessibilityLiveRegion="polite">
          {ended.failed ? ended.text : `Undone: ${ended.text}`}
        </Text>
      ) : null}
      {mine.error && !page ? (
        <Group label="History">
          <Row title="The history could not be read" detail={mine.error} />
        </Group>
      ) : null}
      {page ? (
        <Group label="History">
          {page.entries.length ? (
            page.entries.map((e) => {
              const title = entryTitle(e);
              return (
                <Row
                  key={e.n}
                  title={title}
                  detail={entryDetail(e)}
                  trailing={<Button label="Undo" accessibilityLabel={`Undo: ${title}`} kind="ghost" small disabled={waits || busy} busy={busy && undo?.n === e.n} onPress={() => confirm(e.n, title)} />}
                />
              );
            })
          ) : (
            <Row title="No history yet" detail={page.off ? "Checkpoints are turned off on the computer." : "Nothing changed here since Arakun began to look."} />
          )}
        </Group>
      ) : null}
      {page && waits ? (
        <Text variant="caption" tone="textFaint">
          A turn is running there. Undo when it ends.
        </Text>
      ) : null}
    </View>
  );
}
