// Which server the app talks to. iOS and Android always reach the account
// host; the page asks the server that served it (way.web.ts).
export type Way = "account" | "local" | "update" | "unreachable";

export async function findWay(): Promise<Way> {
  return "account";
}

/** Forgets that the server did not answer, so the next `findWay` asks again. */
export function retryWay(): void {}
