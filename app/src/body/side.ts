// The side of its monitor the body window is on (the core's `side` event) and what
// mirrors with it.
import type { Side } from "../protocol";

/** The slide-in's horizontal offset: positive (from the right) in a right corner, negative
 *  (from the left) in a left one. */
export function slideX(offset: number, side: Side): number {
  return side === "left" ? -offset : offset;
}
