// A page has no Live Activity.
export function liveAllowed(): boolean | null {
  return null;
}
export function useLiveWanted(): boolean | undefined {
  return undefined;
}
export async function setLiveWanted(_on: boolean): Promise<void> {}
export function liveSignedOut(): void {}
