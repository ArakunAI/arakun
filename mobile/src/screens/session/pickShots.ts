// Photos for an agent, from the system's photo picker: drawn no larger than
// the page draws them (phone/src/lib/readShot.ts) and re-encoded as JPEG, so
// what goes through the relay is a few hundred kilobytes. Sending is shared
// (src/lib/shots.ts).
import { ImageManipulator, SaveFormat } from "expo-image-manipulator";
import * as ImagePicker from "expo-image-picker";

import type { Shot } from "../../lib/shots";

export const LONGEST_SIDE = 1568;
/** As many as fit in one message without keeping the person waiting. */
export const MOST_SHOTS = 4;

/** The size to draw a `w`×`h` picture at, or null when it is small enough already. */
export function fit(w: number, h: number): { width: number } | { height: number } | null {
  if (Math.max(w, h) <= LONGEST_SIDE) return null;
  return w >= h ? { width: LONGEST_SIDE } : { height: LONGEST_SIDE };
}

/** The picture at `a.uri` as it is sent; null when it can't be read. */
export async function shrink(a: Pick<ImagePicker.ImagePickerAsset, "uri" | "width" | "height" | "fileName">, i: number): Promise<Shot | null> {
  try {
    const context = ImageManipulator.manipulate(a.uri);
    const size = fit(a.width, a.height);
    if (size) context.resize(size);
    const image = await context.renderAsync();
    const saved = await image.saveAsync({ compress: 0.82, format: SaveFormat.JPEG, base64: true });
    if (!saved.base64) return null;
    const name = (a.fileName || `photo-${i + 1}`).replace(/\.[^.]+$/, "") + ".jpg";
    return { name, b64: saved.base64, thumb: saved.uri };
  } catch {
    // A picture that doesn't decode is left out.
    return null;
  }
}

/** Up to `room` photos the person picks; none when they cancel. */
export async function pickShots(room: number): Promise<Shot[]> {
  if (room <= 0) return [];
  const picked = await ImagePicker.launchImageLibraryAsync({ mediaTypes: ["images"], allowsMultipleSelection: room > 1, selectionLimit: room, quality: 1 });
  if (picked.canceled) return [];
  const shots = await Promise.all(picked.assets.slice(0, room).map(shrink));
  return shots.filter((s): s is Shot => !!s);
}
