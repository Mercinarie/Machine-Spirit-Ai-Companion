// Eye and vent glow (plan Lane A task 4, owner's glow notes). Pure numbers: the scene
// applies them to the Eye/Vents materials, or to sprites on the stand-in.
//
// - At rest: a bright cyan eye, the brightest thing on the character, with a halo and a
//   slow, subtle pulse.
// - Brighter with the voice level and while listening.
// - Amber flicker while the failed mood plays.
// - The vents always glow fainter than the eye.

export const CYAN = { r: 0.35, g: 0.92, b: 1.0 };
export const AMBER = { r: 1.0, g: 0.55, b: 0.12 };

export interface GlowInput {
  /** Latest voice level 0-1 (0 when not speaking). */
  level: number;
  listening: boolean;
  /** ms into the failed mood, or null when it is not playing. */
  failedT: number | null;
  /** 0-1 dimming from a blink or refocus (1 = no dimming). */
  lidOpen: number;
}

export interface GlowOutput {
  /** Eye brightness multiplier (rest ≈ 1). */
  eye: number;
  /** Vents brightness, always below the eye's. */
  vents: number;
  /** Halo sprite opacity 0-1 and size multiplier. */
  haloOpacity: number;
  haloScale: number;
  color: { r: number; g: number; b: number };
  /** The smoothed level, also used for the talking head motion. */
  level: number;
}

export const REST_EYE = 1.0;
export const REST_HALO = 0.32;
/** The slow, subtle pulse at rest: ±PULSE of the brightness over PULSE_S seconds. */
export const PULSE = 0.07;
export const PULSE_S = 3.4;
export const VENT_RATIO = 0.45;
/** Smoothing time constants in ms: quick to rise, slower to fall. */
const ATTACK_MS = 45;
const RELEASE_MS = 200;
const LISTEN_MS = 250;
/** A level older than this is treated as silence (the voice service sends ~30 a second). */
export const LEVEL_STALE_MS = 300;

export class Glow {
  private level = 0;
  private listen = 0;
  private time = 0;
  out: GlowOutput = {
    eye: REST_EYE,
    vents: REST_EYE * VENT_RATIO,
    haloOpacity: REST_HALO,
    haloScale: 1,
    color: { ...CYAN },
    level: 0,
  };

  step(input: GlowInput, dtMs: number): GlowOutput {
    const target = clamp01(input.level);
    const k = target > this.level ? ATTACK_MS : RELEASE_MS;
    this.level += (target - this.level) * (1 - Math.exp(-dtMs / k));
    this.listen += ((input.listening ? 1 : 0) - this.listen) * (1 - Math.exp(-dtMs / LISTEN_MS));
    this.time += dtMs;

    const pulse = 1 + PULSE * Math.sin((2 * Math.PI * this.time) / (PULSE_S * 1000));
    let eye = (REST_EYE + 1.3 * this.level + 0.6 * this.listen) * pulse;
    let color = { ...CYAN };
    if (input.failedT !== null) {
      // Amber, flickering like a failing lumen: two incommensurate waves and a stutter.
      const t = input.failedT / 1000;
      const f = 0.55 + 0.25 * Math.sin(t * 37) + 0.2 * Math.sin(t * 71 + 1.3);
      const stutter = Math.sin(t * 13.7) > 0.82 ? 0.25 : 1;
      eye *= Math.max(0.15, f * stutter) * 1.25;
      color = { ...AMBER };
    }
    eye *= clamp01(input.lidOpen);
    const vents = eye * VENT_RATIO;
    const haloOpacity = Math.min(0.85, REST_HALO * eye + 0.25 * this.level);
    const haloScale = 1 + 0.35 * this.level + 0.15 * this.listen;
    this.out = { eye, vents, haloOpacity, haloScale, color, level: this.level };
    return this.out;
  }

  /**
   * True once the glow has stopped following a change (so the loop can drop to the idle
   * rate). The rest pulse is slow enough for the idle rate and does not count.
   */
  settled(input: GlowInput): boolean {
    return (
      input.failedT === null &&
      Math.abs(clamp01(input.level) - this.level) < 0.005 &&
      Math.abs((input.listening ? 1 : 0) - this.listen) < 0.005
    );
  }
}

/** The lid factor for an idle accent: a blink dims fully, a refocus dips and swells. */
export function lidOpen(accent: { name: "blink" | "eye_refocus"; t: number } | null): number {
  if (!accent) return 1;
  if (accent.name === "blink") {
    const p = accent.t / 180;
    return p >= 1 ? 1 : 0.1 + 0.9 * Math.abs(1 - 2 * p);
  }
  const p = accent.t / 900;
  if (p >= 1) return 1;
  // Dip to 60%, then swell past rest to 115% (the lens refocusing), then settle.
  return 1 - 0.4 * Math.sin(Math.PI * Math.min(1, p * 2)) * (p < 0.5 ? 1 : 0) + (p >= 0.5 ? 0.15 * Math.sin(Math.PI * (p - 0.5) * 2) : 0);
}

function clamp01(v: number): number {
  return v < 0 ? 0 : v > 1 ? 1 : v;
}
