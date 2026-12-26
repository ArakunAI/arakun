// The two columns of a wide window: the sidebar, and the pane that shows a
// screen next to it. Which screens draw themselves differently there asks here.
import { createContext, useContext } from "react";
import { useWindowDimensions } from "react-native";

/** The narrowest window with a sidebar: half a large screen, or a tablet held sideways. */
export const WIDE = 900;
export const SIDEBAR_WIDTH = 288;
/** How wide a screen in the pane grows: lines longer than this are hard to read. */
export const READABLE_WIDTH = 760;

/** Whether the window is wide enough for the sidebar. */
export function useWide(): boolean {
  return useWindowDimensions().width >= WIDE;
}

/**
 * Whether the sidebar is there now. A wide window has none before a computer
 * is picked, so the root layout says it rather than the width.
 */
export const SideContext = createContext(false);

export function useSide(): boolean {
  return useContext(SideContext);
}

/** The space on each side of what the pane shows in a window `width` wide, so it is READABLE_WIDTH at most. */
export function paneGutter(width: number): number {
  return Math.max(0, Math.floor((width - SIDEBAR_WIDTH - READABLE_WIDTH) / 2));
}

/** The same for this window, `taken` of it by a panel; 0 with no sidebar. */
export function usePaneGutter(taken = 0): number {
  const { width } = useWindowDimensions();
  return useSide() ? paneGutter(width - taken) : 0;
}
