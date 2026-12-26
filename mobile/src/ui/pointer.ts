/** What a `Pressable` tells its style. `hovered` is the browser's, under a mouse. */
export interface PressState {
  pressed: boolean;
  hovered?: boolean;
}

/** Whether a mouse or a trackpad is what points here. Never on iOS and Android, where a finger does. */
export function useFinePointer(): boolean {
  return false;
}
