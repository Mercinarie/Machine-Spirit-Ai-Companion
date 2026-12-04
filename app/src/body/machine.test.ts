import { describe, expect, it } from "vitest";
import { BodyMachine, CLIP_MS, ENTER_MS, LEAVE_MS, moodClip, REVEAL_HOLD_MS, type Effect } from "./machine";

/** Steps the machine in 10 ms ticks from `from` to `to`, collecting effects. */
function run(m: BodyMachine, from: number, to: number): Effect[] {
  const out: Effect[] = [];
  for (let t = from; t <= to; t += 10) out.push(...m.tick(t));
  return out;
}

describe("animation state machine", () => {
  it("starts hidden and draws nothing", () => {
    const m = new BodyMachine();
    expect(m.state).toBe("hidden");
    expect(m.visible).toBe(false);
    expect(m.animating(0)).toBe(false);
    expect(m.presence(0)).toBe(0);
  });

  it("show: entering → mood → idle → leaving → hidden, with hidden() once", () => {
    const m = new BodyMachine();
    m.tick(0);
    expect(m.show("done", 3000, 0)).toEqual(["layout"]);
    expect(m.state).toBe("entering");
    run(m, 10, ENTER_MS - 10);
    expect(m.state).toBe("entering");
    expect(m.presence(ENTER_MS / 2)).toBeCloseTo(0.5);
    run(m, ENTER_MS, ENTER_MS + 10);
    expect(m.state).toBe("mood");
    expect(m.oneShot(ENTER_MS + 10)?.name).toBe("done");
    run(m, ENTER_MS + 20, ENTER_MS + CLIP_MS.done + 20);
    expect(m.state).toBe("idle");
    // Hold counts from the end of the slide-in: 3000 ms later it fades.
    const fx = run(m, ENTER_MS + CLIP_MS.done + 30, ENTER_MS + 3000 + LEAVE_MS + 30);
    expect(m.state).toBe("hidden");
    expect(fx.filter((f) => f === "hidden")).toHaveLength(1);
  });

  it("maps moods to clips; info bows", () => {
    expect(moodClip("info")).toBe("bow");
    expect(moodClip("done")).toBe("done");
    expect(moodClip("failed")).toBe("failed");
    expect(moodClip("needs-you")).toBe("needs_you");
  });

  it("a second show while visible plays its mood without sliding in again", () => {
    const m = new BodyMachine();
    m.show("info", 10000, 0);
    run(m, 0, 3000);
    expect(m.state).toBe("idle");
    expect(m.show("failed", 10000, 3000)).toEqual([]);
    expect(m.state).toBe("mood");
    expect(m.oneShot(3100)?.name).toBe("failed");
  });

  it("hide fades out now; a show during the fade comes back from where it was", () => {
    const m = new BodyMachine();
    m.show("info", 10000, 0);
    run(m, 0, 2000);
    expect(m.hide(2000)).toEqual(["layout"]);
    expect(m.state).toBe("leaving");
    expect(m.hide(2010)).toEqual([]);
    run(m, 2010, 2000 + LEAVE_MS / 2);
    const p = m.presence(2000 + LEAVE_MS / 2);
    m.show("done", 5000, 2000 + LEAVE_MS / 2);
    expect(m.state).toBe("entering");
    expect(m.presence(2000 + LEAVE_MS / 2)).toBeCloseTo(p, 1);
  });

  it("listening: slides in when hidden, holds the pose, never fades while on", () => {
    const m = new BodyMachine();
    m.setListening(true, 0);
    expect(m.state).toBe("entering");
    run(m, 0, ENTER_MS + 10);
    expect(m.state).toBe("listening");
    run(m, ENTER_MS + 20, ENTER_MS + REVEAL_HOLD_MS * 2);
    expect(m.state).toBe("listening");
    m.setListening(false, 40000);
    expect(m.state).toBe("idle");
  });

  it("a mood during listening returns to listening", () => {
    const m = new BodyMachine();
    m.setListening(true, 0);
    run(m, 0, 1000);
    m.show("done", 10000, 1000);
    expect(m.state).toBe("mood");
    run(m, 1000, 1000 + CLIP_MS.done + 20);
    expect(m.state).toBe("listening");
  });

  it("the hold pauses while speaking, pointing or heard words wait", () => {
    for (const pause of ["speaking", "pointer", "heard"] as const) {
      const m = new BodyMachine();
      m.show("info", 1000, 0);
      if (pause === "speaking") m.setSpeaking(true);
      else m.setPaused(pause, true);
      run(m, 0, 10000);
      expect(m.state, pause).not.toBe("hidden");
      if (pause === "speaking") m.setSpeaking(false);
      else m.setPaused(pause, false);
      run(m, 10010, 10000 + 1000 + LEAVE_MS + 20);
      expect(m.state, pause).toBe("hidden");
    }
  });

  it("reveal (heard, history) shows the body and holds it at least REVEAL_HOLD_MS", () => {
    const m = new BodyMachine();
    expect(m.reveal(REVEAL_HOLD_MS, 0)).toEqual(["layout"]);
    run(m, 0, ENTER_MS + REVEAL_HOLD_MS - 100);
    expect(m.state).toBe("idle");
    run(m, ENTER_MS + REVEAL_HOLD_MS - 90, ENTER_MS + REVEAL_HOLD_MS + LEAVE_MS + 20);
    expect(m.state).toBe("hidden");
  });

  it("idle has occasional blinks and eye refocuses, and is otherwise not animating", () => {
    const m = new BodyMachine(7);
    m.show("info", 600000, 0);
    const seen = new Set<string>();
    let idleQuiet = 0;
    for (let t = 0; t < 60000; t += 10) {
      m.tick(t);
      const s = m.oneShot(t);
      if (m.state === "idle" && s) seen.add(s.name);
      if (m.state === "idle" && !s && !m.animating(t)) idleQuiet++;
    }
    expect(seen).toEqual(new Set(["blink", "eye_refocus"]));
    expect(idleQuiet).toBeGreaterThan(4000); // most of the minute runs at the idle rate
  });

  it("uses the file's clip lengths when it has them", () => {
    const m = new BodyMachine();
    m.lengths = { ...m.lengths, done: 500 };
    m.show("done", 10000, 0);
    run(m, 0, ENTER_MS + 510);
    expect(m.state).toBe("idle");
  });
});
