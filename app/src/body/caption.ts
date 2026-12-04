// The caption box's logic (plan Lane A task 5, owner's caption notes): what the data
// slate shows, and what [Dismiss] means at the moment. Pure; the DOM view is in
// caption-view.ts.
import { announcementDetail, type Announcement, type Mood } from "../protocol";

/** How many history entries the box lists. */
export const HISTORY_SHOWN = 5;

export type DismissAction =
  /** Tell the core `dismiss(id)` and fade out. */
  | "dismiss"
  /** Heard words are about to be sent: tell the core `cancel_send()`, stay. */
  | "cancel_send"
  /** Nothing to dismiss on the core's side (history, voice only): just fade out. */
  | "close";

export interface CaptionLine {
  mood: Mood;
  meta: string;
  text: string;
}

export interface CaptionView {
  mode: "announcement" | "history" | "voice" | "empty";
  mood: Mood | null;
  meta: string;
  /** The spoken line. */
  text: string;
  /** Longer text than the spoken line, when the announcement carries it. */
  detail: string | null;
  history: CaptionLine[];
  heard: { text: string; final: boolean } | null;
  /** A line under heard words. */
  hint: string | null;
  listening: boolean;
  dismiss: DismissAction;
}

export const MOOD_LABEL: Record<Mood, string> = {
  info: "Notice",
  done: "Complete",
  failed: "Failed",
  "needs-you": "Needs you",
};

export type TimeFormat = (ms: number) => string;

export const clockTime: TimeFormat = (ms) => {
  const d = new Date(ms);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
};

export function metaLine(a: Announcement, time: TimeFormat = clockTime): string {
  const parts = [MOOD_LABEL[a.mood]];
  if (a.item !== undefined) parts.push(`item ${a.item}`);
  if (a.dispatch) parts.push(a.dispatch);
  if (a.created_ms > 0) parts.push(time(a.created_ms));
  return parts.join(" · ");
}

export class Caption {
  announcement: Announcement | null = null;
  history: Announcement[] | null = null;
  heard: { text: string; final: boolean } | null = null;
  listening = false;

  constructor(private time: TimeFormat = clockTime) {}

  onShow(a: Announcement): void {
    this.announcement = a;
    this.history = null;
    this.heard = null;
  }

  onHistory(items: Announcement[]): void {
    this.history = [...items].sort((x, y) => y.created_ms - x.created_ms).slice(0, HISTORY_SHOWN);
  }

  onListening(on: boolean): void {
    this.listening = on;
    if (on) this.heard = null;
  }

  onHeard(text: string, final: boolean): void {
    this.heard = { text, final };
  }

  clearHeard(): void {
    this.heard = null;
  }

  clear(): void {
    this.announcement = null;
    this.history = null;
    this.heard = null;
    this.listening = false;
  }

  /** True while heard words wait to be sent (the hold timer pauses; Dismiss cancels). */
  get pendingSend(): boolean {
    return this.heard?.final === true;
  }

  dismissAction(): DismissAction {
    if (this.pendingSend) return "cancel_send";
    if (this.announcement && !this.history) return "dismiss";
    return "close";
  }

  view(): CaptionView {
    const a = this.announcement;
    let mode: CaptionView["mode"] = "empty";
    if (this.history) mode = "history";
    else if (a) mode = "announcement";
    else if (this.listening || this.heard) mode = "voice";

    let hint: string | null = null;
    if (this.heard && this.heard.final) hint = "Sending to Machine Spirit… [Dismiss] to cancel";
    else if (this.heard) hint = "Hearing…";
    else if (this.listening && mode === "voice") hint = "Speak now…";

    const meta =
      mode === "history"
        ? `Last ${this.history!.length} update${this.history!.length === 1 ? "" : "s"}`
        : mode === "announcement"
          ? metaLine(a!, this.time)
          : "Voice link";

    return {
      mode,
      mood: mode === "announcement" ? a!.mood : null,
      meta,
      text: mode === "announcement" ? a!.text : "",
      detail: mode === "announcement" ? (announcementDetail(a!) ?? null) : null,
      history: (this.history ?? []).map((h) => ({ mood: h.mood, meta: metaLine(h, this.time), text: h.text })),
      heard: this.heard,
      hint,
      listening: this.listening,
      dismiss: this.dismissAction(),
    };
  }
}
