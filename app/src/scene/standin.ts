// The stand-in fallback (plan 2.6, right column): the raw Hunyuan mesh is one fused mesh
// with no names, bones or clips. It already faces +Z; the loader normalises its size and
// origin like any other file. These are the places, in the normalised model space
// (1.0 tall, base centre at the origin, +Z toward the viewer), where the glow sprites go
// and where the caption box must start. Measured on the stand-in in dev.html (?markers).

export const STANDIN = {
  /** The cyan lens, on the viewer's right of the mask. */
  eye: [0.118, 0.556, 0.36] as [number, number, number],
  /** The two rebreather canisters either side of the mouth grille. */
  vents: [
    [-0.095, 0.43, 0.33],
    [0.095, 0.43, 0.33],
  ] as [number, number, number][],
};

/**
 * Framing, shared by the stand-in and the cleaned model (both are normalised to the same
 * space). The camera puts model height `boxTopAt` on the caption box's top edge, so the
 * box hides the cut-off base of the bust (at height 0).
 *
 * `boxTopAt` is only the default: the named setting is the CSS variable `--slate-top-at`
 * in style.css, read at every layout. Keep it at least MIN_BOX_TOP_AT, or the cut can
 * peek out above the box when the head tilts.
 */
export const FRAMING = {
  /** Default model height of the box's top edge: below the skull emblem, on the robe. */
  boxTopAt: 0.05,
  /** Bottom of the skull emblem on the robe, for reference (measured with ?guides). */
  emblemBottom: 0.1,
  top: 1.0,
  /** Room above the hood for head motion, in model heights. */
  headroom: 0.03,
  /** The pivot the code motions turn about (roughly the neck, behind the mask). */
  pivot: [0, 0.36, 0] as [number, number, number],
  /** Depth of the plane the framing is solved on (the front of the robe). */
  planeZ: 0.3,
};

/**
 * Lowest box top that still hides the cut: the largest combined code-motion tilt (idle +
 * listening + talking, about 0.075 rad) lifts a bottom corner of the bust by about 0.033.
 */
export const MIN_BOX_TOP_AT = 0.04;
