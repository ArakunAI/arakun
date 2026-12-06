// What the session asks of you, right above the composer: a permission, a
// question or a secret, each as its card. It draws none for now: the
// header's status and the list say that a session needs you.

import type { ClientMessage, Session } from "../../lib/model";

export interface AsksProps {
  session: Session;
  /** Where it runs, as the header says it. */
  place: string;
  /**
   * Sends an answer and hides its card at once, under `key` (the tool call's
   * id, or `secret:<id>`). False, with a toast, while the computer is away:
   * the card stays.
   */
  onAnswer: (m: ClientMessage, key: string) => boolean;
  /** The keys answered here, whose cards stay hidden before the computer says so. */
  answered: string[];
}

export function Asks(_: AsksProps) {
  return null;
}
