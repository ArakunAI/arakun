// The browser's own focus ring is blue, and a button with only an icon has no
// words to say what it does. This gives public/index.html the ring's color and
// shows such a button's name after a moment under the mouse, or at once when
// the keyboard reaches it.
import { useEffect } from "react";

import { textStyles, useTheme } from "../theme";

const AFTER_MS = 500;

/** The button at or around `at` that shows no words of its own, and its name. */
export function wordless(at: EventTarget | null): { button: HTMLElement; name: string } | null {
  const button = (at as Element | null)?.closest?.<HTMLElement>('[role="button"], button');
  const name = button?.getAttribute("aria-label");
  return button && name && !button.textContent?.trim() ? { button, name } : null;
}

export function usePageMarks(): void {
  const theme = useTheme();
  useEffect(() => {
    document.documentElement.style.setProperty("--focus", theme.color.accent);
    const tip = document.createElement("div");
    // The button says its name to a screen reader already.
    tip.setAttribute("aria-hidden", "true");
    const { fontFamily, fontSize, lineHeight } = textStyles.caption;
    Object.assign(tip.style, {
      position: "fixed",
      // Over a sheet too, which react-native-web puts at 9999.
      zIndex: "10000",
      display: "none",
      pointerEvents: "none",
      whiteSpace: "nowrap",
      padding: `${theme.space.xs}px ${theme.space.md}px`,
      border: `1px solid ${theme.color.border}`,
      borderRadius: `${theme.radius.md}px`,
      background: theme.color.raised,
      color: theme.color.text,
      font: `${fontSize}px/${lineHeight}px "${fontFamily}"`,
    });
    document.body.append(tip);

    let on: HTMLElement | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const hide = () => {
      clearTimeout(timer);
      on = null;
      tip.style.display = "none";
    };
    const show = (button: HTMLElement, name: string) => {
      if (!button.isConnected) return;
      tip.textContent = name;
      tip.style.display = "block";
      const gap = theme.space.sm;
      const at = button.getBoundingClientRect();
      const { width, height } = tip.getBoundingClientRect();
      const under = at.bottom + gap;
      tip.style.top = `${under + height + gap > innerHeight ? at.top - gap - height : under}px`;
      tip.style.left = `${Math.max(gap, Math.min(at.left + (at.width - width) / 2, innerWidth - width - gap))}px`;
    };
    const over = (e: PointerEvent) => {
      if (e.pointerType !== "mouse") return;
      const found = wordless(e.target);
      if (found?.button === on) return;
      hide();
      if (!found) return;
      on = found.button;
      timer = setTimeout(() => show(found.button, found.name), AFTER_MS);
    };
    const focus = (e: FocusEvent) => {
      const found = wordless(e.target);
      hide();
      if (!found?.button.matches(":focus-visible")) return;
      on = found.button;
      show(found.button, found.name);
    };
    // A press may take the button away, and what scrolls leaves its name behind.
    // The button stays the current one, so its name does not come back under a still mouse.
    const away = () => {
      const was = on;
      hide();
      on = was;
    };
    const events: [string, (e: never) => void][] = [
      ["pointerover", over],
      ["focusin", focus],
      ["focusout", hide],
      ["pointerdown", away],
      ["keydown", away],
      ["scroll", away],
    ];
    for (const [name, fn] of events) document.addEventListener(name, fn as EventListener, true);
    return () => {
      hide();
      tip.remove();
      for (const [name, fn] of events) document.removeEventListener(name, fn as EventListener, true);
    };
  }, [theme]);
}
