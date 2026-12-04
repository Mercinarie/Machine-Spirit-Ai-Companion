import { describe, expect, it } from "vitest";
import { FrameLimiter, FrameStats, RenderLoop, type FrameMode } from "./frame-limiter";

/** Counts frames drawn over `seconds` of a display refreshing at `hz`, with jitter. */
function drawn(hz: number, mode: FrameMode, seconds = 10, jitterMs = 0.8): number {
  const l = new FrameLimiter();
  let n = 0;
  let seed = 1;
  const rand = () => ((seed = (seed * 16807) % 2147483647) / 2147483647 - 0.5) * 2;
  for (let i = 0; i < hz * seconds; i++) {
    const t = (i * 1000) / hz + rand() * jitterMs;
    if (l.shouldDraw(t, mode)) n++;
  }
  return n / seconds;
}

describe("frame limiter", () => {
  it.each([60, 75, 120, 144, 165, 240])("caps a %i Hz display at 30 idle and 60 animating", (hz) => {
    expect(drawn(hz, "idle")).toBeGreaterThanOrEqual(29);
    expect(drawn(hz, "idle")).toBeLessThanOrEqual(30.5);
    expect(drawn(hz, "animating")).toBeGreaterThanOrEqual(hz >= 60 ? 58 : hz - 1);
    expect(drawn(hz, "animating")).toBeLessThanOrEqual(60.5);
  });

  it("draws nothing when stopped", () => {
    expect(drawn(144, "stopped")).toBe(0);
  });

  it("does not burst after a stall", () => {
    const l = new FrameLimiter();
    l.shouldDraw(0, "animating");
    expect(l.shouldDraw(500, "animating")).toBe(true);
    expect(l.shouldDraw(507, "animating")).toBe(false);
  });

  it("counts frames per second", () => {
    const s = new FrameStats();
    for (let t = 0; t < 2000; t += 1000 / 30) s.record(t);
    expect(s.fps(2000)).toBeGreaterThanOrEqual(29);
    expect(s.fps(2000)).toBeLessThanOrEqual(31);
    expect(s.fps(5000)).toBe(0);
  });
});

describe("render loop", () => {
  /** A fake requestAnimationFrame at `hz`. */
  function fakeRaf(hz: number) {
    let t = 0;
    let pending: ((t: number) => void) | null = null;
    let requests = 0;
    return {
      raf: (cb: (t: number) => void) => {
        pending = cb;
        requests++;
        return requests;
      },
      caf: () => {
        pending = null;
      },
      advance(seconds: number) {
        const end = t + seconds * 1000;
        while (t < end && pending) {
          t += 1000 / hz;
          const cb = pending;
          pending = null;
          cb(t);
        }
        t = Math.max(t, end);
      },
      get requests() {
        return requests;
      },
      get waiting() {
        return pending !== null;
      },
    };
  }

  it("draws at the cap, then stops asking for frames when the mode is stopped", () => {
    const r = fakeRaf(144);
    let mode: FrameMode = "animating";
    let frames = 0;
    const loop = new RenderLoop({ mode: () => mode, frame: () => frames++ }, r.raf, r.caf);
    loop.wake();
    r.advance(2);
    expect(frames).toBeGreaterThanOrEqual(116);
    expect(frames).toBeLessThanOrEqual(121);
    mode = "idle";
    frames = 0;
    r.advance(2);
    expect(frames).toBeGreaterThanOrEqual(58);
    expect(frames).toBeLessThanOrEqual(61);
    mode = "stopped";
    r.advance(0.05);
    expect(loop.running).toBe(false);
    expect(r.waiting).toBe(false);
    const before = r.requests;
    frames = 0;
    r.advance(5);
    expect(frames).toBe(0);
    expect(r.requests).toBe(before); // no callbacks at all while stopped
    mode = "idle";
    loop.wake();
    r.advance(1);
    expect(frames).toBeGreaterThan(25);
  });
});
