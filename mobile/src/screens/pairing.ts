// A pairing link opened from elsewhere, as arakun://pair?link=<link>. Through
// the relay the app signs in instead, so a pairing link from before sign-in
// (https://<label>.<relay>/#p=<code>&s=<secret>) only gets a sentence. A link
// to the computer's own page (http://<address>/?p=<code>, on this network or
// Tailscale) opens in the browser, which pairs there, once the person says yes.

export type PairingText = { k: "relay" } | { k: "direct"; url: string; host: string } | { k: "unknown" };

export const RELAY_LINK_SENTENCE = "Relay links are no longer used. Sign in to reach your computers.";
export const NOT_A_LINK_SENTENCE = "That is not a pairing link. Scan the code in Arakun's Phone tab.";

export function pairingText(text: string): PairingText {
  let url: URL;
  try {
    url = new URL(text.trim());
  } catch {
    return { k: "unknown" };
  }
  if ((url.protocol !== "https:" && url.protocol !== "http:") || !url.hostname) return { k: "unknown" };
  const fields = new Set(url.hash.replace(/^#/, "").split("&").map((f) => f.split("=")[0]));
  if (fields.has("p") && fields.has("s")) return { k: "relay" };
  return url.searchParams.get("p") ? { k: "direct", url: url.toString(), host: url.hostname } : { k: "unknown" };
}
