import type { InboxSession } from "./model";
import { waiting } from "./sessions";

/** What a browser's tab says: the session open, and how many need the person. */
export function tabTitle(inbox: InboxSession[], path: string): string {
  const open = /^\/s\/([^/]+)$/.exec(path)?.[1];
  const title = open ? inbox.find((s) => s.id === decodeURIComponent(open))?.title : "";
  const needs = waiting(inbox).length;
  return (needs ? `(${needs}) ` : "") + (title || "Arakun");
}
