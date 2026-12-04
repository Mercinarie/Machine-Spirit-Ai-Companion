// Frame control (plan Lane A task 6): 30 frames a second when idle, 60 while animating,
// no frames at all when hidden or still. The limiter is pure; the loop below drives it
// from requestAnimationFrame and stops asking for frames when the mode is "stopped".

export type FrameMode = "stopped" | "idle" | "animating";

export const FPS: Record<Exclude<FrameMode, "stopped">, number> = { idle: 30, animating: 60 };

/**
 * Decides, for each display refresh, whether to draw. It keeps a deadline one frame
 * interval after the last drawn frame and draws on the first refresh that reaches it
 * (with a quarter-interval tolerance, so a 60 Hz display at a 60 cap draws every refresh
 * despite jitter). Falling far behind resets the deadline instead of drawing a burst.
 */
export class FrameLimiter {
  private next: number | null = null;

  shouldDraw(now: number, mode: FrameMode): boolean {
    if (mode === "stopped") {
      this.next = null;
      return false;
    }
    const interval = 1000 / FPS[mode];
    if (this.next === null || now - this.next > interval) {
      this.next = now + interval;
      return true;
    }
    if (now >= this.next - interval / 4) {
      this.next += interval;
      return true;
    }
    return false;
  }

  reset(): void {
    this.next = null;
  }
}

/** Frames drawn, and the rate over the last second, for the dev overlay. */
export class FrameStats {
  drawn = 0;
  private times: number[] = [];

  record(now: number): void {
    this.drawn++;
    this.times.push(now);
    while (this.times.length && this.times[0] <= now - 1000) this.times.shift();
  }

  /** Frames in the last second before `now`. */
  fps(now: number): number {
    while (this.times.length && this.times[0] <= now - 1000) this.times.shift();
    return this.times.length;
  }
}

export interface LoopHooks {
  /** What the frame cap should be right now. */
  mode(now: number): FrameMode;
  /** Draw one frame. */
  frame(now: number): void;
}

/**
 * The render loop. While the mode is "stopped" no animation frame is requested at all, so
 * the page does no work; call `wake()` when an event may need frames again.
 */
export class RenderLoop {
  readonly stats = new FrameStats();
  private limiter = new FrameLimiter();
  private handle: number | null = null;

  constructor(
    private hooks: LoopHooks,
    private raf: (cb: (t: number) => void) => number = (cb) => requestAnimationFrame(cb),
    private caf: (h: number) => void = (h) => cancelAnimationFrame(h),
  ) {}

  get running(): boolean {
    return this.handle !== null;
  }

  wake(): void {
    if (this.handle === null) this.handle = this.raf(this.step);
  }

  stop(): void {
    if (this.handle !== null) this.caf(this.handle);
    this.handle = null;
    this.limiter.reset();
  }

  private step = (t: number): void => {
    this.handle = null;
    const mode = this.hooks.mode(t);
    if (mode === "stopped") {
      this.limiter.reset();
      return;
    }
    if (this.limiter.shouldDraw(t, mode)) {
      this.hooks.frame(t);
      this.stats.record(t);
    }
    this.handle = this.raf(this.step);
  };
}
