// Photos picked on the page: drawn small and re-encoded as JPEG so what goes
// over the socket is a few hundred kilobytes. Uses the DOM's canvas, so it
// stays with the page; sending is shared (mobile/src/lib/shots.ts).

import type { Shot } from "../../../mobile/src/lib/shots";

const LONGEST_SIDE = 1568;

/** `file` made small enough to send, or null when it is not a picture that decodes. */
export async function readShot(file: File): Promise<Shot | null> {
  if (!file || !/^image\//.test(file.type)) return null;
  const url = URL.createObjectURL(file);
  try {
    const img = new Image();
    img.src = url;
    await img.decode();
    const scale = Math.min(1, LONGEST_SIDE / Math.max(img.width, img.height));
    const w = Math.max(1, Math.round(img.width * scale));
    const h = Math.max(1, Math.round(img.height * scale));
    const c = document.createElement("canvas");
    c.width = w;
    c.height = h;
    c.getContext("2d")?.drawImage(img, 0, 0, w, h);
    const blob = await new Promise<Blob | null>((res) => c.toBlob(res, "image/jpeg", 0.82));
    if (!blob) return null;
    const b64 = await new Promise<string>((res) => {
      const r = new FileReader();
      r.onload = () => res(String(r.result).split(",")[1] || "");
      r.onerror = () => res("");
      r.readAsDataURL(blob);
    });
    if (!b64) return null;
    return { name: file.name || "photo.jpg", b64, thumb: c.toDataURL("image/jpeg", 0.3) };
  } finally {
    URL.revokeObjectURL(url);
  }
}
