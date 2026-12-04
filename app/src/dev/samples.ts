// Sample events for dev.html and the self-fed demo (VITE_MS_DEMO). Nothing here talks
// to the core; it only builds contract 2.3 events.
import type { Announcement, BodyEvent, Mood } from "../protocol";

let n = 0;
export function announcement(mood: Mood, text: string, extra: Partial<Announcement> = {}): Announcement {
  n++;
  return {
    id: `d0000000-0000-4000-8000-${String(n).padStart(12, "0")}`,
    source: "say",
    mood,
    text,
    created_ms: Date.now(),
    ...extra,
  };
}

export const LINES: Record<Mood, string> = {
  info: "The Machine Spirit is awake.",
  done: "The 3D test is complete. The Machine Spirit is pleased.",
  failed: "Lane C tests has failed. The rite must be repeated.",
  "needs-you": "Your decision is required: pick the voice sample.",
};

export const LONG_LINE =
  "Lane A body is complete. The caption box, the eye glow, the frame caps and the harness page are in; " +
  "the swap test passed with a model carrying every contract name, and the stand-in still loads with every fallback. " +
  "The Machine Spirit is pleased with this rite.";

export function show(mood: Mood, text = LINES[mood], hold_ms = 10000, extra: Partial<Announcement> = {}): BodyEvent {
  return { type: "show", announcement: announcement(mood, text, extra), hold_ms };
}

export function historyEvent(): BodyEvent {
  const t = Date.now();
  return {
    type: "history",
    items: [
      announcement("failed", LINES.failed, { source: "watcher", dispatch: "ctx_000000000002", created_ms: t - 300000 }),
      announcement("info", "While you were in battle: 2 jobs finished, 1 needs your decision.", { source: "roundup", created_ms: t - 200000 }),
      announcement("done", LINES.done, { source: "watcher", item: 12, created_ms: t - 60000 }),
    ],
  };
}

/**
 * A speech-like loudness envelope: syllables of ~180 ms grouped into words and phrases,
 * with pauses between phrases. Deterministic for a given time.
 */
export function speechLevel(tMs: number): number {
  const phrase = tMs % 2600;
  if (phrase > 2100) return 0.02; // pause between phrases
  const syl = (phrase % 180) / 180;
  const word = Math.floor(phrase / 540);
  const amp = 0.45 + 0.35 * Math.abs(Math.sin(word * 1.7 + Math.floor(tMs / 2600)));
  return Math.max(0.02, amp * Math.sin(Math.PI * syl) ** 0.7);
}

/** Feeds `speechLevel` at 30 a second for `ms`, wrapped in speak_start and speak_end. */
export function speak(emit: (e: BodyEvent) => void, ms: number): () => void {
  emit({ type: "speak_start" });
  const start = performance.now();
  const id = window.setInterval(() => {
    const t = performance.now() - start;
    if (t >= ms) {
      stop();
      return;
    }
    emit({ type: "level", rms: speechLevel(t) });
  }, 1000 / 30);
  let done = false;
  const stop = () => {
    if (done) return;
    done = true;
    clearInterval(id);
    emit({ type: "speak_end" });
  };
  return stop;
}

/** The self-fed demo loop used to measure frame rate and memory in the real window. */
export function runDemo(emit: (e: BodyEvent) => void): void {
  const moods: Mood[] = ["done", "needs-you", "failed", "info"];
  let i = 0;
  const once = () => {
    const mood = moods[i++ % moods.length];
    emit(show(mood, LINES[mood], 9000));
    window.setTimeout(() => speak(emit, 2600), 900);
  };
  once();
  window.setInterval(once, 20000);
}
