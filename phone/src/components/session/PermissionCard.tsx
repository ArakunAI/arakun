// What the agent wants to do, with what it would touch, and the answers: allow
// once and deny side by side, and "always" apart, since it lasts the session.
// The card folds like the question does, to read the log first.

import { type KeyboardEvent, type MouseEvent, type PointerEvent, useCallback, useEffect, useRef, useState } from "react";
import { Icon } from "../../lib/icons";
import type { Entry } from "../../../../mobile/src/lib/model";
import { toast } from "../../../../mobile/src/lib/toast";
import "./PermissionCard.css";

export interface PermissionOption {
  id: string;
  name: string;
  /** allow_once, allow_always, reject_once… */
  kind: string;
}

export interface Permission {
  tool_call_id: string;
  title: string;
  options: PermissionOption[];
}

/**
 * Taps that undo nothing take two: the first arms for `windowMs`. `tap()`
 * says whether this tap is the second one in time.
 */
export function useArmed(windowMs = 3000): [armed: boolean, tap: () => boolean, disarm: () => void] {
  const [at, setAt] = useState(0);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const disarm = useCallback(() => {
    clearTimeout(timer.current);
    setAt(0);
  }, []);
  const tap = useCallback(() => {
    clearTimeout(timer.current);
    if (at && Date.now() - at < windowMs) {
      setAt(0);
      return true;
    }
    setAt(Date.now());
    timer.current = setTimeout(() => setAt(0), windowMs);
    return false;
  }, [at, windowMs]);
  return [at !== 0, tap, disarm];
}

const isPressKey = (key: string) => key === "Enter" || key === " ";

/**
 * Answers once the finger, the mouse button, Enter or Space has stayed down
 * for `ms`. Two presses of Enter or Space answer too, and so do two clicks
 * that come with no pointer going down, which is how a screen reader clicks:
 * the first one arms, as `useArmed` does. A quick tap of the finger says to
 * hold instead.
 */
export function useHold(ms = 700, onDone: () => void) {
  const [holding, setHolding] = useState(false);
  const [armed, tap] = useArmed(3000);
  const pressed = useRef(false);
  const done = useRef(false);
  // A key went down here: the click the browser makes from it is not a screen reader's.
  const keyed = useRef(false);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const latest = useRef(onDone);
  latest.current = onDone;
  useEffect(() => () => clearTimeout(timer.current), []);
  const start = () => {
    done.current = false;
    setHolding(true);
    clearTimeout(timer.current);
    timer.current = setTimeout(() => {
      setHolding(false);
      done.current = true;
      navigator.vibrate?.(15);
      latest.current();
    }, ms);
  };
  const stop = () => {
    clearTimeout(timer.current);
    setHolding(false);
  };
  // No click comes after this.
  const cancel = () => {
    pressed.current = false;
    stop();
  };
  const second = () => tap() && latest.current();
  return {
    holding,
    armed,
    handlers: {
      onPointerDown(ev: PointerEvent) {
        ev.preventDefault();
        pressed.current = true;
        start();
      },
      onPointerUp: stop,
      onPointerLeave: cancel,
      onPointerCancel: cancel,
      // The key comes up elsewhere: the hold must not answer on its own.
      onBlur() {
        keyed.current = false;
        stop();
      },
      onKeyDown(ev: KeyboardEvent) {
        if (!isPressKey(ev.key)) return;
        ev.preventDefault();
        keyed.current = true;
        if (!ev.repeat) start();
      },
      onKeyUp(ev: KeyboardEvent) {
        if (!isPressKey(ev.key)) return;
        ev.preventDefault();
        // Space clicks on the way up, after this.
        setTimeout(() => (keyed.current = false));
        stop();
        if (done.current) done.current = false;
        else second();
      },
      onClick(ev: MouseEvent) {
        ev.preventDefault();
        const byPointer = pressed.current;
        pressed.current = false;
        if (keyed.current) return;
        // The click that ends a hold that answered.
        if (done.current) {
          done.current = false;
          return;
        }
        if (byPointer) toast("Hold to allow");
        else second();
      },
    },
  };
}

function HoldButton({ option, onAnswer }: { option: PermissionOption; onAnswer: (id: string) => void }) {
  const { holding, armed, handlers } = useHold(700, () => onAnswer(option.id));
  const verb = option.name.toLowerCase();
  return (
    <button type="button" className={`btn hold${holding ? " holding" : ""}${armed ? " armed" : ""}`} aria-label={armed ? undefined : `Hold to ${verb}, or press twice`} {...handlers}>
      <i />
      <span>{armed ? `Press again to ${verb}` : `Hold to ${verb}`}</span>
    </button>
  );
}

function AlwaysButton({ option, onAnswer }: { option: PermissionOption; onAnswer: (id: string) => void }) {
  const [armed, tap] = useArmed(3000);
  return (
    <button type="button" className="always" onClick={() => tap() && onAnswer(option.id)}>
      <span className="warn">!</span>
      <span className="grow">
        <span className={`t${armed ? " armed" : ""}`}>{armed ? "Tap again to always allow" : option.name}</span>
        <span className="s">For the rest of this session · tap twice</span>
      </span>
    </button>
  );
}

export interface PermissionCardProps {
  permission: Permission;
  onAnswer: (optionId: string) => void;
  /** Where the session runs, said under the command. */
  place?: string;
  /** The tool call that asks, for its kind and the files it would touch. */
  tool?: Entry;
}

export function PermissionCard({ permission: p, onAnswer, place, tool }: PermissionCardProps) {
  const [folded, setFolded] = useState(false);
  const kind = tool?.kind ? String(tool.kind) : "";
  const diffs = (tool?.diffs as { path: string }[] | undefined) ?? [];
  const files = diffs.map((d) => String(d.path).split(/[\\/]/).pop());
  const where = [place, ...files.slice(0, 3)].filter(Boolean).join(" · ");
  const always = p.options.filter((o) => o.kind === "allow_always");
  // Deny first, then Allow: the thumb rests on the right.
  const main = p.options.filter((o) => o.kind !== "allow_always").reverse();
  return (
    <div className={`perm${folded ? " folded" : ""}`}>
      <button type="button" className="phead" aria-expanded={!folded} onClick={() => setFolded(!folded)}>
        <span className="label">
          <span className="dot needs" />
          Asks permission
        </span>
        {kind ? <span className="kind">{kind}</span> : null}
        <span className="peek">{p.title}</span>
        <Icon name="chevron" />
      </button>
      <div className="pbody">
        <div className="what">
          <code>{p.title}</code>
        </div>
        {where ? <div className="where">{where}</div> : null}
        <div className="opts">
          {main.map((o) =>
            o.kind.startsWith("allow") ? (
              <HoldButton key={o.id} option={o} onAnswer={onAnswer} />
            ) : (
              <button key={o.id} type="button" className="btn outline" onClick={() => onAnswer(o.id)}>
                {o.name}
              </button>
            ),
          )}
        </div>
        {always.map((o) => (
          <AlwaysButton key={o.id} option={o} onAnswer={onAnswer} />
        ))}
      </div>
    </div>
  );
}
