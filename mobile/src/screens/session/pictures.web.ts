// Pictures pasted or dropped on a message, read as the ones picked are.
import { useEffect, useLayoutEffect, useRef, useState } from "react";

import type { Shot } from "../../lib/shots";
import { toast } from "../../ui";
import type { Pictures } from "./pictures";
import { MOST_SHOTS, shrink } from "./pickShots";

/** The pictures of a paste or a drop. */
export function picturesOf(data: Pick<DataTransfer, "files"> | null): File[] {
  return [...(data?.files ?? [])].filter((f) => f.type.startsWith("image/"));
}

async function read(file: File, i: number): Promise<Shot | null> {
  const uri = URL.createObjectURL(file);
  try {
    const { width, height } = await createImageBitmap(file);
    return await shrink({ uri, width, height, fileName: file.name }, i);
  } catch {
    // Not a picture this browser can read.
    return null;
  } finally {
    URL.revokeObjectURL(uri);
  }
}

export function usePictures(now: Pictures): boolean {
  const [over, setOver] = useState(false);
  const latest = useRef(now);
  useLayoutEffect(() => {
    latest.current = now;
  });
  useEffect(() => {
    const area = () => latest.current.area.current as unknown as HTMLElement | null;
    // A screen under this one in the stack stays mounted, with no size.
    const shown = () => !!area()?.getClientRects().length;
    const inside = (e: Event) => !!area()?.contains(e.target as Node);

    const take = async (files: File[]) => {
      const { room, add } = latest.current;
      if (files.length > room) toast(`A message takes up to ${MOST_SHOTS} photos`);
      const shots = (await Promise.all(files.slice(0, room).map(read))).filter((s): s is Shot => !!s);
      if (shots.length < Math.min(files.length, room)) toast("This picture can't be read");
      if (shots.length) add(shots);
    };

    const onPaste = (e: ClipboardEvent) => {
      const files = picturesOf(e.clipboardData);
      // Text copied from a document brings a picture of itself: the text is what was meant.
      if (!files.length || e.clipboardData?.types.includes("text/plain")) return;
      if (!shown() || !(inside(e) || e.target === document.body)) return;
      e.preventDefault();
      void take(files);
    };
    const onDragOver = (e: DragEvent) => {
      if (!e.dataTransfer?.types.includes("Files") || !shown()) return;
      // Everywhere in the page: the browser would leave it to open the file.
      e.preventDefault();
      const here = inside(e);
      e.dataTransfer.dropEffect = here ? "copy" : "none";
      setOver(here);
    };
    const onDragLeave = (e: DragEvent) => {
      if (!e.relatedTarget) setOver(false);
    };
    const onDrop = (e: DragEvent) => {
      if (!e.dataTransfer?.types.includes("Files") || !shown()) return;
      e.preventDefault();
      setOver(false);
      const files = picturesOf(e.dataTransfer);
      if (!inside(e)) return;
      if (files.length) void take(files);
      else toast("Only pictures can be added");
    };
    document.addEventListener("paste", onPaste);
    document.addEventListener("dragover", onDragOver);
    document.addEventListener("dragleave", onDragLeave);
    document.addEventListener("drop", onDrop);
    return () => {
      document.removeEventListener("paste", onPaste);
      document.removeEventListener("dragover", onDragOver);
      document.removeEventListener("dragleave", onDragLeave);
      document.removeEventListener("drop", onDrop);
    };
  }, []);
  return over;
}
