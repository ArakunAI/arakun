// The bottom of the session: the queued prompts, the stop row while the agent works, photos to
// send, the shortcuts or what `/` and `@` complete, and the box. The keyboard's return key writes a new
// line: a prompt often has several, and a half-written one sent by accident
// sets the agent to work. Only the button sends.

import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { accept, type Command, complete, type Completion, wants } from "../../../../mobile/src/lib/complete";
import { BLANK, type Cut, cutSends } from "../../../../mobile/src/lib/drafts";
import { Icon } from "../../lib/icons";
import type { Session } from "../../../../mobile/src/lib/model";
import { agentName } from "../../../../mobile/src/lib/places";
import { readShot } from "../../lib/readShot";
import type { Shot } from "../../../../mobile/src/lib/shots";
import { toast } from "../../../../mobile/src/lib/toast";
import { CutsRow, usedCut } from "./Shortcuts";
import { Shots } from "./Shots";
import { Queue } from "./Queue";
import { StopRow } from "./StopRow";
import "./Composer.css";

const MAX_BOX = 140;

export interface ComposerProps {
  session: Session;
  draft: string;
  setDraft: (text: string) => void;
  shots: Shot[];
  setShots: (update: (shots: Shot[]) => Shot[]) => void;
  /** Sends what is written, or `text` instead; `now` stops a running turn for it. */
  onSubmit: (opts: { now?: boolean; text?: string }) => void;
  /** Stop tapped twice, with nothing written. */
  onCancel: () => void;
  /** Queued prompt `index` tapped to take back. */
  onTakeBack: (index: number, text: string) => void;
  onResumeQueue: () => void;
  onOpenCuts: () => void;
  /** The session's slash commands, for `/`. */
  commands: Command[];
  /** Its project's files, for `@`; null until the computer sent them. */
  files: string[] | null;
  /** The computer sent only part of the files. */
  filesCut: boolean;
  /** `@` was typed and there are no files yet: ask the computer. */
  onNeedFiles: () => void;
}

export function Composer({ session: s, draft, setDraft, shots, setShots, onSubmit, onCancel, onTakeBack, onResumeQueue, onOpenCuts, commands, files, filesCut, onNeedFiles }: ComposerProps) {
  const box = useRef<HTMLTextAreaElement>(null);
  const picker = useRef<HTMLInputElement>(null);
  const [writing, setWriting] = useState(false);
  // The keyboard changes kind for a shortcut with a blank; the blur that takes is not the person leaving.
  const switching = useRef(false);
  const hasDraft = draft.trim().length > 0 || shots.length > 0;
  // Where the caret is, for the word it completes; null while the box is not focused.
  const [caret, setCaret] = useState<number | null>(null);
  // A list taken away with Escape stays away until the word changes.
  const [dismissed, setDismissed] = useState<string | null>(null);
  const word = caret === null ? null : `${caret}:${draft}`;
  const wanted = caret === null ? null : wants(draft, caret);
  const asking = wanted?.kind === "file" && files === null;
  useEffect(() => {
    if (asking) onNeedFiles();
  }, [asking, onNeedFiles]);
  const completion = useMemo<Completion | null>(
    () => (caret === null || word === dismissed ? null : complete(draft, caret, commands, files, filesCut)),
    [caret, draft, commands, files, filesCut, word, dismissed],
  );
  const noteCaret = (ta: HTMLTextAreaElement) => setCaret(ta.selectionStart === ta.selectionEnd ? ta.selectionStart : null);

  const pick = (c: Completion, i: number) => {
    const ta = box.current;
    if (!ta || !c.items[i]) return;
    const next = accept(draft, c, c.items[i]);
    ta.value = next.text;
    ta.focus();
    ta.setSelectionRange(next.caret, next.caret);
    setCaret(next.caret);
    setDraft(next.text);
  };

  // The box grows with what is written, up to a few lines.
  useLayoutEffect(() => {
    const ta = box.current;
    if (!ta) return;
    ta.style.height = "auto";
    if (draft) ta.style.height = `${Math.min(MAX_BOX, ta.scrollHeight)}px`;
  }, [draft]);

  const pickCut = (picked: Cut) => {
    const c = usedCut(picked.id);
    const ta = box.current;
    if (!c || !ta) return;
    if (cutSends(c)) return onSubmit({ text: c.text });
    const at = c.text.indexOf(BLANK);
    const before = ta.value && !/\s$/.test(ta.value) ? `${ta.value} ` : ta.value;
    const numeric = at >= 0;
    // The keyboard only changes kind when the field is focused again.
    if (numeric !== (ta.inputMode === "numeric")) {
      switching.current = true;
      ta.blur();
      ta.inputMode = numeric ? "numeric" : "text";
      switching.current = false;
    }
    const value = before + c.text.replace(BLANK, "");
    ta.value = value;
    ta.focus();
    const pos = numeric ? before.length + at : value.length;
    ta.setSelectionRange(pos, pos);
    setDraft(value);
  };

  const waiting = s.status !== "working" && !hasDraft;
  // A message sent while the agent works waits for its turn to end.
  const hint = s.status === "working" ? "Queue a follow-up" : `Message ${s.agent ? agentName(s.agent) : "the agent"}`;
  return (
    <>
      <Queue session={s} onTakeBack={onTakeBack} onResume={onResumeQueue} />
      <StopRow session={s} hasDraft={hasDraft} onStop={() => (hasDraft ? onSubmit({ now: true }) : onCancel())} />
      <Shots shots={shots} onRemove={(i) => setShots((all) => all.filter((_, k) => k !== i))} />
      {completion ? (
        <Completions completion={completion} onPick={(i) => pick(completion, i)} />
      ) : writing || waiting ? (
        <CutsRow writing={writing} onUse={pickCut} onMore={onOpenCuts} />
      ) : null}
      <form
        className="composer"
        onSubmit={(ev) => {
          ev.preventDefault();
          onSubmit({});
          // Sending puts the keyboard away so the reply has the screen.
          box.current?.blur();
        }}
      >
        <textarea
          ref={box}
          rows={1}
          placeholder={hint}
          aria-label={hint}
          value={draft}
          onChange={(ev) => {
            setDraft(ev.target.value);
            noteCaret(ev.target);
          }}
          onSelect={(ev) => noteCaret(ev.currentTarget)}
          onKeyDown={(ev) => {
            if (ev.key === "Escape" && completion) {
              ev.preventDefault();
              setDismissed(word);
            } else if (ev.key === "Tab" && completion?.items.length) {
              // A hardware keyboard: Tab takes the first row, as on the desktop.
              ev.preventDefault();
              pick(completion, 0);
            }
          }}
          onFocus={(ev) => {
            setWriting(true);
            noteCaret(ev.currentTarget);
          }}
          onBlur={(ev) => {
            if (switching.current) return;
            setCaret(null);
            ev.currentTarget.inputMode = "text";
            // After the tap that took the focus has landed on its button.
            setTimeout(() => setWriting(document.activeElement === box.current), 200);
          }}
        />
        <div className="cbar">
          <button className="iconbtn" type="button" aria-label="Attach photos" onClick={() => picker.current?.click()}>
            <Icon name="image" />
          </button>
          <span className="grow" />
          <button className="btn" type="submit" aria-label="Send" disabled={!hasDraft}>
            <Icon name="send" />
          </button>
        </div>
      </form>
      <input
        ref={picker}
        type="file"
        accept="image/*"
        multiple
        hidden
        onChange={(ev) => {
          const picked = [...(ev.target.files ?? [])];
          ev.target.value = "";
          for (const f of picked) {
            readShot(f)
              .then((shot) => shot && setShots((all) => [...all, shot]))
              .catch(() => toast("Could not read that photo"));
          }
        }}
      />
    </>
  );
}

/** What `/` or `@` completes, over the box. A tap puts it in the draft. */
function Completions({ completion: c, onPick }: { completion: Completion; onPick: (i: number) => void }) {
  return (
    // A tap on the list must not take the keyboard down.
    <div className={`completions ${c.kind}`} onMouseDown={(ev) => ev.preventDefault()}>
      {c.cut ? <p className="cnote">{c.items.length ? "Some files are not listed. Type more of the name." : "No match among the files listed. Type the path."}</p> : null}
      {c.items.length ? (
        <div className="clist" role="listbox" aria-label={c.kind === "command" ? "Commands" : "Files"}>
          {c.items.map((item, i) => (
            <button key={item.label} type="button" role="option" aria-selected={i === 0} className="crow" onClick={() => onPick(i)}>
              <span className="clabel">{item.label}</span>
              {item.detail ? <span className="cdetail">{item.detail}</span> : null}
            </button>
          ))}
        </div>
      ) : null}
    </div>
  );
}
