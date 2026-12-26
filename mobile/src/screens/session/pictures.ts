// Pictures pasted or dropped on a message: a browser's. On iOS and Android the
// photo picker is the only way in; pictures.web.ts has the rest.
import type { ComponentRef, RefObject } from "react";
import type { View } from "react-native";

import type { Shot } from "../../lib/shots";

export interface Pictures {
  /** What takes a drop, and a paste made inside it. */
  area: RefObject<ComponentRef<typeof View> | null>;
  /** How many more the message has room for. */
  room: number;
  add: (shots: Shot[]) => void;
}

/** Hands `add` the pictures pasted or dropped on `area`. Whether some are held over it now. */
export function usePictures(_: Pictures): boolean {
  return false;
}
