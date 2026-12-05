// TypeScript mirror of the contracts in crates/ms-protocol (plan sections 2.2 and 2.3).
// The Rust types are the source of truth; docs/contracts/*.json are the samples the
// tests here parse too.

export type Source = "watcher" | "say" | "roundup" | "system";
export type Mood = "info" | "done" | "failed" | "needs-you";
export const MOODS: readonly Mood[] = ["info", "done", "failed", "needs-you"];

/** 2.2. `item`, `dispatch` and `detail` are optional and left out when absent. */
export interface Announcement {
  id: string;
  source: Source;
  mood: Mood;
  text: string;
  item?: number;
  dispatch?: string;
  /** Longer caption text, never spoken; at most 600 characters, lines split by "\n". */
  detail?: string;
  created_ms: number;
}

/** The longer text the caption slate shows under the spoken line, if there is one. */
export function announcementDetail(a: Announcement): string | undefined {
  const d = a.detail;
  return typeof d === "string" && d.trim() !== "" ? d : undefined;
}

/** 2.3 core to body, emitted on the Tauri event `ms://body`, tagged by `type`. */
export type BodyEvent =
  | { type: "show"; announcement: Announcement; hold_ms: number }
  | { type: "speak_start" }
  | { type: "speak_end" }
  | { type: "level"; rms: number }
  | { type: "listening"; on: boolean }
  | { type: "heard"; text: string; final: boolean }
  | { type: "history"; items: Announcement[] }
  | { type: "hide" }
  /** Which side of its monitor the window is on; the body mirrors to match (default right). */
  | { type: "side"; side: Side }
  /** The brain started an answer; [Dismiss] sends `id` back to stop it. */
  | { type: "reply_start"; id: string }
  /** The answer so far: the whole text each time (secrets already taken out). */
  | { type: "reply_delta"; id: string; text: string }
  /** The answer is complete or was cut off; the core hides the slate later. */
  | { type: "reply_end"; id: string };

export type Side = "left" | "right";

export const BODY_EVENT = "ms://body";
export const BODY_EVENT_TYPES: readonly BodyEvent["type"][] = [
  "show",
  "speak_start",
  "speak_end",
  "level",
  "listening",
  "heard",
  "history",
  "hide",
  "side",
  "reply_start",
  "reply_delta",
  "reply_end",
];

/** A clickable rectangle in CSS pixels from the window's top left. */
export interface HitRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** Body to core: Tauri command names (ms_protocol::body_commands) and their arguments. */
export interface BodyCommands {
  body_ready: undefined;
  dismiss: { id: string };
  cancel_send: undefined;
  open_history: undefined;
  context_menu: undefined;
  hit_regions: { rects: HitRect[] };
  hidden: undefined;
  /** The owner started dragging the character; the core moves the window. */
  move_start: undefined;
  /** The owner pressed a corner grip; the core resizes the window, keeping proportions. */
  resize_start: { grip: Grip };
}

/** A resize grip: the window corner it sits in. */
export type Grip = "tl" | "tr" | "bl" | "br";
export type BodyCommand = keyof BodyCommands;

/** Longest announcement text, in Unicode characters (ms_protocol::MAX_TEXT_CHARS). */
export const MAX_TEXT_CHARS = 300;

/** The 2.2 text rules (ms_protocol::validate_text): not blank, ≤300 chars, no control chars. */
export function validText(text: string): boolean {
  if (text.trim() === "") return false;
  if ([...text].length > MAX_TEXT_CHARS) return false;
  // Rust's char::is_control is the Unicode Cc category: U+0000-001F and U+007F-009F.
  return !/[\u0000-\u001f\u007f-\u009f]/.test(text);
}

/** Checks the shape of an incoming event; anything else is ignored (and logged). */
export function isBodyEvent(v: unknown): v is BodyEvent {
  if (typeof v !== "object" || v === null) return false;
  const e = v as Record<string, unknown>;
  switch (e.type) {
    case "show":
      return isAnnouncement(e.announcement) && typeof e.hold_ms === "number";
    case "speak_start":
    case "speak_end":
    case "hide":
      return true;
    case "level":
      return typeof e.rms === "number" && Number.isFinite(e.rms);
    case "listening":
      return typeof e.on === "boolean";
    case "heard":
      return typeof e.text === "string" && typeof e.final === "boolean";
    case "history":
      return Array.isArray(e.items) && e.items.every(isAnnouncement);
    case "side":
      return e.side === "left" || e.side === "right";
    case "reply_start":
    case "reply_end":
      return typeof e.id === "string";
    case "reply_delta":
      return typeof e.id === "string" && typeof e.text === "string";
    default:
      return false;
  }
}

export function isAnnouncement(v: unknown): v is Announcement {
  if (typeof v !== "object" || v === null) return false;
  const a = v as Record<string, unknown>;
  return (
    typeof a.id === "string" &&
    typeof a.text === "string" &&
    typeof a.created_ms === "number" &&
    MOODS.includes(a.mood as Mood) &&
    ["watcher", "say", "roundup", "system"].includes(a.source as string)
  );
}
