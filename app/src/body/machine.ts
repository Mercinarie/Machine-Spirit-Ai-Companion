// The body's animation state machine (plan Lane A task 3). Plain TypeScript, no DOM or
// three.js: time comes in as milliseconds, so the tests can drive it.
//
//   hidden ─show/listening/reveal─▶ entering ─▶ mood ─▶ idle ─hold runs out─▶ leaving ─▶ hidden
//                                         └──▶ listening ◀─▶ idle
import type { Mood } from "../protocol";

export type BodyState = "hidden" | "entering" | "idle" | "mood" | "listening" | "leaving";

/** Clip names of contract 2.6. The scene plays the file's clip or the code motion. */
export type ClipName = "idle" | "eye_refocus" | "blink" | "bow" | "listening" | "done" | "failed" | "needs_you";
export type MoodClip = "bow" | "done" | "failed" | "needs_you";
export type AccentClip = "blink" | "eye_refocus";

export const ENTER_MS = 650;
export const LEAVE_MS = 450;
/** How long each one-shot clip runs (the code motions use the same lengths). */
export const CLIP_MS: Record<MoodClip | AccentClip, number> = {
  bow: 1400,
  done: 1300,
  failed: 1700,
  needs_you: 1900,
  blink: 180,
  eye_refocus: 900,
};
/** How long the box stays when it shows heard words or history with no announcement. */
export const REVEAL_HOLD_MS = 15000;
/** Idle accents: a blink every 3-7 s, an eye refocus every 9-16 s. */
const BLINK_GAP: [number, number] = [3000, 7000];
const REFOCUS_GAP: [number, number] = [9000, 16000];

/** The update moods map to clips; info gets the small bow. */
export function moodClip(m: Mood): MoodClip {
  switch (m) {
    case "done":
      return "done";
    case "failed":
      return "failed";
    case "needs-you":
      return "needs_you";
    default:
      return "bow";
  }
}

/** Something the body must do as a result of a step. */
export type Effect =
  /** The fade-out finished: tell the core `hidden()` and stop drawing. */
  | "hidden"
  /** What is on screen moved: report the clickable rectangles again. */
  | "layout";

/** Why the hold timer is paused: pointer over the body, heard words pending, an answer arriving. */
export type PauseReason = "pointer" | "heard" | "reply";

export interface Accent {
  name: AccentClip;
  start: number;
}

/** Small seeded generator so tests repeat (mulberry32). */
export function seeded(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

export class BodyMachine {
  state: BodyState = "hidden";
  /** When the current state began (ms). */
  since = 0;
  /** The mood clip playing (state `mood`) or waiting for the slide-in to end. */
  clip: MoodClip | null = null;
  listeningOn = false;
  speaking = false;
  /** Hold time left before the fade-out, counted only while nothing pauses it. */
  holdLeft = 0;
  accent: Accent | null = null;
  /** One-shot clip lengths: the code motions' by default, the file's clips when it has them. */
  lengths: Record<MoodClip | AccentClip, number> = { ...CLIP_MS };

  private pauses = new Set<PauseReason>();
  private lastTick: number | null = null;
  private nextBlink = 0;
  private nextRefocus = 0;
  private rand: () => number;
  private moodStart = 0;

  constructor(seed = 1) {
    this.rand = seeded(seed);
  }

  get visible(): boolean {
    return this.state !== "hidden";
  }

  /** `show`: slide in if needed, play the mood, hold for `holdMs`. */
  show(mood: Mood, holdMs: number, now: number): Effect[] {
    this.holdLeft = Math.max(0, holdMs);
    this.clip = moodClip(mood);
    if (this.state === "hidden" || this.state === "leaving") return this.enter(now);
    if (this.state === "entering") return []; // the mood plays when the slide-in ends
    this.startMood(now);
    return [];
  }

  /** `listening`: the listening pose while on; slide in if hidden. */
  setListening(on: boolean, now: number): Effect[] {
    this.listeningOn = on;
    if (on) {
      if (this.state === "hidden" || this.state === "leaving") {
        this.holdLeft = Math.max(this.holdLeft, REVEAL_HOLD_MS);
        return this.enter(now);
      }
      if (this.state === "idle") this.go("listening", now);
      return [];
    }
    if (this.state === "listening") this.go("idle", now);
    return [];
  }

  setSpeaking(on: boolean): void {
    this.speaking = on;
  }

  /** Heard words or history: make sure the body is on screen, with at least `holdMs`. */
  reveal(holdMs: number, now: number): Effect[] {
    this.holdLeft = Math.max(this.holdLeft, holdMs);
    if (this.state === "hidden" || this.state === "leaving") return this.enter(now);
    return [];
  }

  /** `hide` or [Dismiss]: fade out now. */
  hide(now: number): Effect[] {
    if (this.state === "hidden" || this.state === "leaving") return [];
    this.clip = null;
    this.accent = null;
    this.go("leaving", now);
    return ["layout"];
  }

  setPaused(reason: PauseReason, on: boolean): void {
    if (on) this.pauses.add(reason);
    else this.pauses.delete(reason);
  }

  get paused(): boolean {
    return this.pauses.size > 0 || this.listeningOn || this.speaking;
  }

  /** Advances time. Call once per frame, and on every event. */
  tick(now: number): Effect[] {
    const dt = this.lastTick === null ? 0 : Math.max(0, now - this.lastTick);
    this.lastTick = now;
    const out: Effect[] = [];
    switch (this.state) {
      case "entering":
        if (now - this.since >= ENTER_MS) {
          if (this.clip) this.startMood(now);
          else this.go(this.listeningOn ? "listening" : "idle", now);
          out.push("layout");
        }
        break;
      case "mood":
        if (this.clip && now - this.moodStart >= this.lengths[this.clip]) {
          this.clip = null;
          this.go(this.listeningOn ? "listening" : "idle", now);
        }
        break;
      case "leaving":
        if (now - this.since >= LEAVE_MS) {
          this.go("hidden", now);
          this.holdLeft = 0;
          out.push("hidden", "layout");
        }
        return out;
      case "hidden":
        return out;
      default:
        break;
    }
    this.runAccents(now);
    if (this.state !== "entering" && !this.paused) {
      this.holdLeft -= dt;
      if (this.holdLeft <= 0) out.push(...this.hide(now));
    }
    return out;
  }

  /** 0 → 1 over the slide-in, 1 while shown, 1 → 0 over the fade-out, 0 hidden. */
  presence(now: number): number {
    switch (this.state) {
      case "hidden":
        return 0;
      case "entering":
        return Math.min(1, (now - this.since) / ENTER_MS);
      case "leaving":
        return Math.max(0, 1 - (now - this.since) / LEAVE_MS);
      default:
        return 1;
    }
  }

  /** The one-shot clip to play now and its time in ms, if any. */
  oneShot(now: number): { name: MoodClip | AccentClip; t: number } | null {
    if (this.state === "mood" && this.clip) return { name: this.clip, t: now - this.moodStart };
    if (this.accent) return { name: this.accent.name, t: now - this.accent.start };
    return null;
  }

  /** True while something moves fast enough to want 60 frames a second. */
  animating(now: number): boolean {
    switch (this.state) {
      case "hidden":
      case "idle":
        return this.speaking || this.accent !== null;
      case "listening":
        return this.speaking || now - this.since < 600;
      default:
        return true;
    }
  }

  private enter(now: number): Effect[] {
    const wasLeaving = this.state === "leaving";
    // Coming back mid-fade starts the slide-in from where the fade had got to.
    const from = wasLeaving ? this.presence(now) : 0;
    this.go("entering", now - from * ENTER_MS);
    this.accent = null;
    if (this.nextBlink <= now) this.scheduleAccents(now);
    return ["layout"];
  }

  private startMood(now: number): void {
    this.moodStart = now;
    this.accent = null;
    this.go("mood", now);
  }

  private go(s: BodyState, now: number): void {
    this.state = s;
    this.since = now;
  }

  private scheduleAccents(now: number): void {
    this.nextBlink = now + this.between(BLINK_GAP);
    this.nextRefocus = now + this.between(REFOCUS_GAP);
  }

  private runAccents(now: number): void {
    if (this.accent && now - this.accent.start >= this.lengths[this.accent.name]) this.accent = null;
    if (this.state !== "idle") return;
    if (this.accent) return;
    if (now >= this.nextRefocus) {
      this.accent = { name: "eye_refocus", start: now };
      this.nextRefocus = now + this.between(REFOCUS_GAP);
      this.nextBlink = Math.max(this.nextBlink, now + this.lengths.eye_refocus + 500);
    } else if (now >= this.nextBlink) {
      this.accent = { name: "blink", start: now };
      this.nextBlink = now + this.between(BLINK_GAP);
    }
  }

  private between([lo, hi]: [number, number]): number {
    return lo + this.rand() * (hi - lo);
  }
}
