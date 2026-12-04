// Code motions with the contract's clip names (plan 2.6, right column): what the body
// plays for any clip the model file does not have. They move the whole model about a
// pivot near the neck. Units: radians, model heights (the model is 1.0 tall).
//
// Model faces +Z toward the camera: +rx bows the head toward the viewer, ry turns it,
// +rz tilts it to the viewer's left. Tilts (rz) lift a bottom corner of the bust, so their
// sum stays under about 0.075 rad: see MIN_BOX_TOP_AT in standin.ts.
import type { AccentClip, MoodClip } from "../body/machine";
import { CLIP_MS } from "../body/machine";

export interface Pose {
  rx: number;
  ry: number;
  rz: number;
  x: number;
  y: number;
  z: number;
  /** Scale multiplier (1 = none). */
  s: number;
}

export const REST: Readonly<Pose> = { rx: 0, ry: 0, rz: 0, x: 0, y: 0, z: 0, s: 1 };

export function pose(p: Partial<Pose> = {}): Pose {
  return { ...REST, ...p };
}

export function addPose(a: Pose, b: Pose): Pose {
  return { rx: a.rx + b.rx, ry: a.ry + b.ry, rz: a.rz + b.rz, x: a.x + b.x, y: a.y + b.y, z: a.z + b.z, s: a.s * b.s };
}

export function scalePose(p: Pose, k: number): Pose {
  return { rx: p.rx * k, ry: p.ry * k, rz: p.rz * k, x: p.x * k, y: p.y * k, z: p.z * k, s: 1 + (p.s - 1) * k };
}

const TAU = Math.PI * 2;

/** Rise over the first `a` of the clip, hold, fall over the last `a`. */
function plateau(p: number, a = 0.25): number {
  if (p <= 0 || p >= 1) return 0;
  const e = (x: number) => x * x * (3 - 2 * x);
  if (p < a) return e(p / a);
  if (p > 1 - a) return e((1 - p) / a);
  return 1;
}

/** `idle` (loop): breathing through the rebreather and a slow sway. */
export function idlePose(tMs: number): Pose {
  const t = tMs / 1000;
  const breath = Math.sin((TAU * t) / 3.8);
  return pose({
    y: 0.005 * breath,
    s: 1 + 0.004 * breath,
    rz: 0.01 * Math.sin((TAU * t) / 7.3),
    ry: 0.02 * Math.sin((TAU * t) / 11.1),
    rx: 0.008 * Math.sin((TAU * t) / 3.8 + 0.6),
  });
}

/** One-shot clips. `tMs` past the clip's length gives REST. */
export function clipPose(name: MoodClip | AccentClip, tMs: number): Pose {
  const p = tMs / CLIP_MS[name];
  if (p < 0 || p >= 1) return pose();
  switch (name) {
    case "bow": {
      const b = Math.sin(Math.PI * p) ** 2;
      return pose({ rx: 0.2 * b, y: -0.01 * b });
    }
    case "done": {
      // Two nods.
      const n = Math.sin(TAU * p) ** 2;
      return pose({ rx: 0.13 * n, y: -0.006 * n });
    }
    case "failed": {
      // A head shake that dies away, head a little down.
      const env = (1 - p) * Math.min(1, p * 8);
      return pose({ ry: 0.16 * Math.sin(TAU * 3 * p) * env, rx: 0.05 * Math.sin(Math.PI * p) });
    }
    case "needs_you": {
      // Leans in toward the viewer and holds.
      const l = plateau(p);
      return pose({ rx: 0.1 * l, z: 0.06 * l, y: -0.01 * l, s: 1 + 0.035 * l });
    }
    case "eye_refocus":
      return pose({ rz: 0.025 * Math.sin(Math.PI * p) });
    case "blink":
      return pose();
  }
}

/** `listening`: head up with a small curious tilt; `blend` 0-1 eases it in and out. */
export function listeningPose(blend: number): Pose {
  return scalePose(pose({ rx: -0.08, rz: 0.03, y: 0.008 }), blend);
}

/**
 * Head tilts and small nods while talking, driven by the voice level (owner's note):
 * nods come on syllable onsets (a fast follower rising above a slow one), and the tilt
 * leans one way per phrase, switching side when a new phrase starts after a pause.
 */
export class TalkMotion {
  private fast = 0;
  private slow = 0;
  private nod = 0;
  private tilt = 0;
  private side = 1;
  private quietMs = 1000;

  step(level: number, dtMs: number): Pose {
    const f = (tau: number) => 1 - Math.exp(-dtMs / tau);
    if (level < 0.04) this.quietMs += dtMs;
    else {
      if (this.quietMs > 350) this.side = -this.side;
      this.quietMs = 0;
    }
    this.fast += (level - this.fast) * f(30);
    this.slow += (level - this.slow) * f(260);
    const onset = Math.max(0, Math.min(0.5, this.fast - this.slow));
    this.nod += (onset - this.nod) * f(70);
    this.tilt += (this.side * Math.min(1, this.slow * 1.6) - this.tilt) * f(400);
    return pose({ rx: 0.16 * this.nod, rz: 0.035 * this.tilt, y: -0.004 * this.nod });
  }

  /** True when the motion has died away. */
  get still(): boolean {
    return this.fast < 0.002 && this.slow < 0.002 && this.nod < 0.0005 && Math.abs(this.tilt) < 0.002;
  }
}
