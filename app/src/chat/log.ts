// What the panel shows, as plain data: the conversation with past updates in line, the
// answer streaming in, and the user's typed question waiting for the core's echo. The
// DOM view (panel.ts) draws it; this file has no DOM, so it is tested directly.
import type { Mood, Source } from "../protocol";
import type { Entry, PanelEvent } from "./protocol";

/** Lines kept in the panel (older ones scroll away; conversation.jsonl keeps 80 messages). */
export const MAX_LINES = 200;
/** A heard line this soon after a typed send is the echo of that send. */
export const ECHO_MS = 3000;

export interface Line {
  /** Stable key for the view. */
  key: string;
  t: number;
  kind: "owner" | "spirit" | "update";
  text: string;
  origin?: "voice" | "typed";
  brain?: string;
  mood?: Mood;
  source?: Source;
  detail?: string;
  /** The answer this line is (spirit lines that streamed in). */
  replyId?: string;
  /** Still arriving. */
  live?: boolean;
  /** Addressed to Orca ("/orca ...", "tell Orca ..."): forwarded, not answered by him. */
  toOrca?: boolean;
}

/** True for text the core forwards to Orca (core.rs `addressed_to_orca`, typed rules). */
export function addressedToOrca(text: string): boolean {
  return /^\s*(\/orca(\s|$)|tell\s+orca(?![\p{L}\p{N}]))/iu.test(text);
}

export class ChatLog {
  lines: Line[] = [];
  /** The answer streaming in, if any. */
  streaming: string | null = null;
  /** A typed question sent and not yet echoed by the core: its text and when. */
  pending: { text: string; at: number } | null = null;
  private n = 0;

  private key(prefix: string): string {
    this.n += 1;
    return `${prefix}-${this.n}`;
  }

  /** The panel opened: what the core remembers, oldest first. Lines already streaming in stay. */
  init(entries: Entry[]): void {
    const live = this.lines.filter((l) => l.live);
    this.lines = entries.map((e) => ({
      ...e,
      key: this.key("e"),
      toOrca: e.kind === "owner" && addressedToOrca(e.text) ? true : undefined,
    }));
    this.lines.push(...live);
    this.trim();
  }

  /** The owner sent a typed question; the core echoes it as a final `heard`. */
  sent(text: string, now: number): void {
    this.pending = { text, at: now };
  }

  /** True when a typed send was never echoed (the core was listening or sending, and
   *  ignored it): the view gives the words back to the input box. */
  unanswered(now: number): string | null {
    if (this.pending && now - this.pending.at >= ECHO_MS) {
      const t = this.pending.text;
      this.pending = null;
      return t;
    }
    return null;
  }

  /** One event from the core. Returns true when the lines changed. */
  apply(e: PanelEvent, now: number): boolean {
    switch (e.type) {
      case "init":
        this.init(e.entries);
        return true;
      case "docked":
        return false;
      case "lane": {
        // The status line shows it (panel.ts); the answer's line is labelled with it.
        const l = this.reply(e.id);
        if (l.brain === e.brain) return false;
        l.brain = e.brain;
        return true;
      }
      case "forgotten": {
        // The conversation is gone from his memory, so from the panel too; updates stay.
        const before = this.lines.length;
        this.lines = this.lines.filter((l) => l.kind === "update");
        this.streaming = null;
        this.pending = null;
        return this.lines.length !== before;
      }
      case "heard": {
        if (!e.final || e.text.trim() === "") return false;
        const typed = this.pending !== null && now - this.pending.at < ECHO_MS;
        if (typed) this.pending = null;
        this.push({
          key: this.key("o"),
          t: Date.now(),
          kind: "owner",
          text: e.text,
          origin: typed ? "typed" : "voice",
          toOrca: addressedToOrca(e.text) ? true : undefined,
        });
        return true;
      }
      case "reply_start":
        this.streaming = e.id;
        this.reply(e.id);
        return true;
      case "reply_delta": {
        const l = this.reply(e.id);
        l.text = e.text;
        return true;
      }
      case "reply_end": {
        const l = this.lines.find((x) => x.replyId === e.id);
        if (l) l.live = false;
        if (this.streaming === e.id) this.streaming = null;
        // An answer that ended with no words (it failed: the core shows why as an update).
        if (l && l.text.trim() === "") this.lines = this.lines.filter((x) => x !== l);
        return true;
      }
      case "show": {
        const a = e.announcement;
        if (this.lines.some((l) => l.key === a.id)) return false;
        this.push({
          key: a.id,
          t: a.created_ms,
          kind: "update",
          text: a.text,
          mood: a.mood,
          source: a.source,
          detail: a.detail,
        });
        return true;
      }
    }
  }

  /** The line of answer `id`, made if it is not there yet (the panel may open mid-answer). */
  private reply(id: string): Line {
    let l = this.lines.find((x) => x.replyId === id);
    if (!l) {
      l = { key: this.key("r"), t: Date.now(), kind: "spirit", text: "", replyId: id, live: true };
      this.push(l);
    }
    return l;
  }

  private push(l: Line): void {
    this.lines.push(l);
    this.trim();
  }

  private trim(): void {
    if (this.lines.length > MAX_LINES) this.lines.splice(0, this.lines.length - MAX_LINES);
  }
}
