// This phone's push keys, which the computer seals every notice to. The page
// has none of its own: its browser keeps them for its service worker. iOS and
// Android keep theirs in keys.ios.ts and keys.android.ts.

/** The public half, as the subscription in `POST /push` carries it. */
export interface PublicKeys {
  p256dh: string;
  auth: string;
}

/** The keys kept, or new ones kept now; null where they cannot be kept. */
export async function subscriptionKeys(): Promise<PublicKeys | null> {
  return null;
}

/** Signed out: notices already sealed to the old keys can no longer be read. */
export async function forgetKeys(): Promise<void> {}
