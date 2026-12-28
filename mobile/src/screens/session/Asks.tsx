// What the session asks of you, right above the composer: a permission, a
// question or a secret, each as its card. A card goes once it is answered
// here, before the computer says so, or once the computer clears it.

import { useContext, useEffect, useRef } from "react";
import { AccessibilityInfo, View } from "react-native";

import { LinkContext, type Link } from "../../lib/link";
import type { ClientMessage, Session } from "../../lib/model";
import { useTheme } from "../../theme";
import { feel, toast } from "../../ui";
import { type Permission, PermissionCard, permissionLine } from "./PermissionCard";
import { type Question, QuestionCard } from "./QuestionCard";
import { SecretCard } from "./SecretCard";
import type { SecretRequest } from "./SecretParts";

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

/**
 * Says a card that has just come, once, for a screen reader: it comes in
 * below where the reader is, as the phone page's live region says it.
 */
function useAnnounce(key: string | null, words: string) {
  const said = useRef<string | null>(null);
  useEffect(() => {
    if (!key || said.current === key) return;
    said.current = key;
    AccessibilityInfo.announceForAccessibility(words);
  }, [key, words]);
}

/** Whether the agent of `session` still waits for the secret `id`, also once the person has left its screen. */
function waits(link: Link | null, session: string, id: number): boolean {
  const now = link?.getState();
  const s = now?.session;
  if (s?.id === session && s.loaded) return (s.secret as SecretRequest | null | undefined)?.id === id;
  return now?.inbox.find((r) => r.id === session)?.asks?.kind === "secret";
}

export function Asks({ session: s, place, onAnswer, answered }: AsksProps) {
  const theme = useTheme();
  const link = useContext(LinkContext);
  const p = s.permission as Permission | null;
  const q = s.question as Question | null;
  const secret = s.secret as SecretRequest | null | undefined;
  const showP = p && !answered.includes(p.tool_call_id) ? p : null;
  const showQ = q && !answered.includes(q.tool_call_id) ? q : null;
  const showS = secret && !answered.includes(`secret:${secret.id}`) ? secret : null;
  useAnnounce(showP?.tool_call_id ?? null, `Asks permission: ${showP ? permissionLine(showP) : ""}`);
  useAnnounce(showQ?.tool_call_id ?? null, `Question: ${showQ?.questions[0]?.question ?? ""}`);
  useAnnounce(showS ? `secret:${showS.id}` : null, `Secret: ${showS?.label ?? ""}`);
  if (!showP && !showQ && !showS) return null;
  return (
    <View style={{ gap: theme.space.md, paddingHorizontal: theme.space.lg, paddingTop: theme.space.md }}>
      {showP ? (
        <PermissionCard
          key={showP.tool_call_id}
          permission={showP}
          place={place}
          tool={s.entries.find((e) => e.type === "tool" && e.id === showP.tool_call_id)}
          onAnswer={(option) => {
            const o = showP.options.find((x) => x.id === option);
            // An automation runs later, unseen: allow the one read here, never one that took its place.
            const call = showP.automation ? { call: showP.tool_call_id } : {};
            if (!onAnswer({ type: "permission", session: s.id, option, ...call }, showP.tool_call_id) || !o) return;
            // Allow was felt when its hold completed.
            if (!o.kind.startsWith("allow")) feel("light");
            toast(o.kind.startsWith("allow") ? `${o.name} ✓` : o.name);
          }}
        />
      ) : null}
      {showQ ? (
        <QuestionCard
          key={showQ.tool_call_id}
          question={showQ}
          onAnswer={(answers) => onAnswer({ type: "answer", session: s.id, answers }, showQ.tool_call_id)}
          onSkip={() => onAnswer({ type: "skip_question", session: s.id }, showQ.tool_call_id)}
        />
      ) : null}
      {showS ? (
        <SecretCard
          key={showS.id}
          secret={showS}
          // The computer refuses it too; this keeps it off the network.
          onSave={(values) => showS.private && onAnswer({ type: "secret", session: s.id, id: showS.id, values }, `secret:${showS.id}`)}
          waits={() => waits(link, s.id, showS.id)}
          onDecline={() => onAnswer({ type: "secret", session: s.id, id: showS.id }, `secret:${showS.id}`)}
        />
      ) : null}
    </View>
  );
}
