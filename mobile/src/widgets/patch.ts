// A notice applied to the list the widgets draw, so a widget says a session
// needs you the moment the notice comes, with the app closed. Android does
// this here (src/push/task.android.ts); iOS opens a notice in the
// notification service extension, which runs no JavaScript, so
// modules/push/ios/Shared/WidgetPatch.swift does the same in Swift. Both read
// test/watch/patch.json: change them together.

import type { PushNotice } from "../push/notice";
import { byRank, MAX_ROWS, WATCH_V, type WatchRow, type WatchSnapshot } from "../watch/format";

/** What a notice says of its session; a kind from a newer computer says nothing. */
const STATUS: Record<string, WatchRow["status"]> = { input: "needs_input", error: "error", done: "idle" };

/**
 * `list` with the notice's session as the notice says it is, at unix second
 * `at`; null when the notice changes nothing here: signed out, another
 * version of the format, a kind this app does not know, or no session.
 */
export function patch(list: WatchSnapshot, n: Pick<PushNotice, "kind" | "session" | "title" | "body">, at: number): WatchSnapshot | null {
  const status = STATUS[n.kind];
  if (list.v !== WATCH_V || list.computer === null || !status || !n.session) return null;
  const old = list.sessions.find((r) => r.id === n.session);
  // What it asked is answered or replaced: the old words and the old request go.
  const asks = status === "needs_input" ? n.body : status === "error" ? "Stopped with an error" : "";
  const row: WatchRow = {
    id: n.session,
    title: n.title || old?.title || "Untitled session",
    ...(old?.project ? { project: old.project } : {}),
    status,
    updated: at,
    ...(asks ? { asks } : {}),
  };
  const sessions = [row, ...list.sessions.filter((r) => r.id !== n.session)].sort(byRank).slice(0, MAX_ROWS);
  return { ...list, at, sessions };
}
