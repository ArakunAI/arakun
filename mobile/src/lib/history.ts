// What a row of an environment's history says, and how an undo ended: the
// words only, so they are the same in the sheet and in the panel.
import { agoText } from "./format";
import type { HistoryEntry, PutBack } from "./model";

const AGENTS: Record<string, string> = { claude: "Claude Code", codex: "Codex", opencode: "OpenCode", droid: "Droid", devin: "Devin" };

function plural(n: number, one: string): string {
  return n === 1 ? `1 ${one}` : `${n} ${one}s`;
}

function short(sha: string | undefined): string {
  return (sha ?? "").slice(0, 8);
}

/** What an entry was, in one line: "Turn 3 · 2 files", "1 commit", "Undo of entry 4 · 1 file". */
export function entryTitle(e: HistoryEntry): string {
  const files = plural(e.files ?? 0, "file");
  const commits = e.commits?.length ? plural(e.commits.length, "commit") : "";
  switch (e.kind) {
    case "turn":
      return [e.turn ? `Turn ${e.turn}` : "Agent's turn", files, commits].filter(Boolean).join(" · ");
    case "edit":
      return `Edits to ${files}`;
    case "git":
      if (e.after?.branch !== e.before?.branch) return `Branch ${e.before?.branch ?? "detached"} → ${e.after?.branch ?? "detached"}`;
      return commits || `Branch moved to ${short(e.after?.head)}`;
    case "restore":
      return `Files restored · ${files}`;
    case "undo":
      return [e.undoes ? `Undo of entry ${e.undoes}` : "Undo", files].join(" · ");
    case "sync":
      return `Sync · ${files}`;
    case "land":
      return `Landing · ${files}`;
    case "named":
      return [e.name || "Checkpoint", files].join(" · ");
    default:
      return files;
  }
}

/** Under the title: who and when. */
export function entryDetail(e: HistoryEntry, now: number = Date.now() / 1000): string {
  const who = e.agent ? (AGENTS[e.agent] ?? e.agent) : e.kind === "git" || e.kind === "edit" ? "between turns" : "";
  return [who, agoText(e.at, now)].filter(Boolean).join(" · ");
}

/** Why the computer put nothing back. */
export function refusedText(refused: NonNullable<PutBack["refused"]>): string {
  if (refused === "turn_open") return "A turn is running there. Undo when it ends.";
  if (refused === "no_checkpoint") return "The checkpoint of that entry is no longer kept.";
  if (refused === "no_repository") return "Git did not answer in that folder.";
  if (typeof refused === "object") {
    if (typeof refused.failed === "string") return refused.failed;
    if ("no_entry" in refused) return "The history no longer has that entry.";
    if ("branch_moved" in refused) {
      const by = refused.branch_moved;
      return typeof by === "number" ? `The branch moved since, in entry ${by}. Undo that entry first.` : "The branch is not where that entry left it.";
    }
  }
  return "The computer did not undo it.";
}

/** How an undo ended, and whether it failed. */
export function undoneText(back: PutBack): { text: string; failed: boolean } {
  if (back.refused) return { text: refusedText(back.refused), failed: true };
  const said = [`${plural(back.files, "file")} put back`];
  if (back.head) said.push(`branch back at ${short(back.head)}`);
  if (back.skipped) said.push(`${plural(back.skipped, "file")} left alone, changed again since`);
  if (back.pushed) said.push("a remote still has the commits");
  return { text: said.join(" · "), failed: false };
}
