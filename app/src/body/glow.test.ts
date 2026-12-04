import { describe, expect, it } from "vitest";
import { AMBER, CYAN, Glow, lidOpen, PULSE, PULSE_S, REST_EYE, REST_HALO, VENT_RATIO, type GlowInput } from "./glow";

const rest: GlowInput = { level: 0, listening: false, failedT: null, lidOpen: 1 };

function settle(g: Glow, input: GlowInput, ms = 2000) {
  let o = g.step(input, 16);
  for (let t = 0; t < ms; t += 16) o = g.step(input, 16);
  return o;
}

describe("eye glow", () => {
  it("rests cyan with a halo and a slow, subtle pulse", () => {
    const g = new Glow();
    settle(g, rest);
    let lo = Infinity, hi = -Infinity;
    for (let t = 0; t < PULSE_S * 1000; t += 16) {
      const o = g.step(rest, 16);
      lo = Math.min(lo, o.eye);
      hi = Math.max(hi, o.eye);
      expect(o.color).toEqual(CYAN);
      expect(o.haloOpacity).toBeGreaterThan(REST_HALO * (1 - PULSE) - 0.01);
    }
    expect(lo).toBeCloseTo(REST_EYE * (1 - PULSE), 2);
    expect(hi).toBeCloseTo(REST_EYE * (1 + PULSE), 2);
    expect(g.settled(rest)).toBe(true);
  });

  it("brightens with the voice level, quickly up and more slowly down", () => {
    const g = new Glow();
    settle(g, rest);
    const loud = { ...rest, level: 0.8 };
    let o = g.step(loud, 50);
    const after50 = o.level;
    o = settle(g, loud);
    expect(after50).toBeGreaterThan(0.5); // attack ~45 ms
    expect(o.eye).toBeGreaterThan((REST_EYE + 0.9) * (1 + PULSE));
    expect(o.haloOpacity).toBeGreaterThan(REST_HALO);
    const down = g.step(rest, 50).level;
    expect(down).toBeGreaterThan(0.6 * 0.8 * 0.9 - 0.2); // release ~200 ms: still high
    expect(g.settled(rest)).toBe(false);
  });

  it("brightens while listening", () => {
    const g = new Glow();
    expect(settle(g, { ...rest, listening: true }).eye).toBeGreaterThan((REST_EYE + 0.4) * (1 + PULSE));
  });

  it("flickers amber while the failed mood plays", () => {
    const g = new Glow();
    const values = new Set<number>();
    for (let t = 0; t < 1500; t += 16) {
      const o = g.step({ ...rest, failedT: t }, 16);
      expect(o.color).toEqual(AMBER);
      values.add(Math.round(o.eye * 20));
    }
    expect(values.size).toBeGreaterThan(5);
    expect(g.settled({ ...rest, failedT: 100 })).toBe(false);
    expect(settle(g, rest).color).toEqual(CYAN);
  });

  it("vents always glow fainter than the eye", () => {
    const g = new Glow();
    for (const input of [rest, { ...rest, level: 1 }, { ...rest, listening: true }, { ...rest, failedT: 300 }]) {
      const o = g.step(input, 16);
      expect(o.vents).toBeLessThan(o.eye);
      expect(o.vents).toBeCloseTo(o.eye * VENT_RATIO);
    }
  });

  it("dims for a blink and dips and swells for a refocus", () => {
    expect(lidOpen(null)).toBe(1);
    expect(lidOpen({ name: "blink", t: 90 })).toBeCloseTo(0.1);
    expect(lidOpen({ name: "blink", t: 400 })).toBe(1);
    expect(lidOpen({ name: "eye_refocus", t: 225 })).toBeLessThan(0.7);
    expect(lidOpen({ name: "eye_refocus", t: 675 })).toBeGreaterThan(1.1);
  });
});
