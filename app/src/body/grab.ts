// Dragging and resizing the body. The body only notices
// the gesture; the core moves or resizes the window and remembers the spot per monitor.
import type { Grip } from "../protocol";

/** The corner grips, in the order they are drawn. */
export const GRIPS: readonly Grip[] = ["tl", "tr", "bl", "br"];

/** How far (CSS pixels) the pointer must move with the button held before a press on the
 *  character becomes a drag rather than a click (which opens the history). */
export const DRAG_THRESHOLD_PX = 5;

/** How long the grips stay after the pointer leaves the body, so it can reach them. */
export const GRIP_LINGER_MS = 1500;

/** True once a press has moved far enough to be a drag. */
export function movedEnough(from: { x: number; y: number }, to: { x: number; y: number }): boolean {
  return Math.hypot(to.x - from.x, to.y - from.y) >= DRAG_THRESHOLD_PX;
}
