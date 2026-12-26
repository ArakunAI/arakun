/** Whether a mouse or a trackpad is what points here. Never on iOS and Android, where a finger does. */
export function useFinePointer(): boolean {
  return false;
}
