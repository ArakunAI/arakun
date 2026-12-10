// iOS and Android reach computers only through the account, so they are never
// paired with a computer's own server; the page is (paired.web.ts).
export function isPaired(): boolean {
  return false;
}

export function setPaired(_on: boolean): void {}

export function usePaired(): boolean {
  return false;
}
