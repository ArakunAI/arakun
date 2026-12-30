/** A message that may be an error, as far as a refusal goes. */
interface MaybeRefusal {
  type: string;
  unknown?: string;
  message?: string;
}

/**
 * The request `msg` refuses because the computer is too old to know it: a
 * message's `type`, or the `op` of a git call.
 */
export function refused(msg: MaybeRefusal): string | undefined {
  if (msg.type !== "error") return undefined;
  // A computer from before `unknown` has the name in the words only.
  return msg.unknown ?? /^bad message: unknown variant `([^`]*)`/.exec(msg.message ?? "")?.[1];
}
