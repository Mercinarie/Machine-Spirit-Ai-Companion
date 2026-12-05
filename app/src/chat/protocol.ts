// The chat panel's side of the core's contract (app/src-tauri/src/chat.rs is the source
// of truth). The core sends the panel, on `ms://chat`, the body events it shows (contract
// 2.3: show, heard, reply_start, reply_delta, reply_end) and its own: init, docked, lane
// (which lane gave an answer) and forgotten (Forget everything). The panel calls only the commands below (capabilities/chat.json).
import { isAnnouncement, isBodyEvent, type BodyEvent, type Mood, type Source } from "../protocol";

export const CHAT_EVENT = "ms://chat";

/** One line the panel opens with: the conversation and past updates, oldest first. */
export interface Entry {
  /** Unix ms. */
  t: number;
  kind: "owner" | "spirit" | "update";
  text: string;
  origin?: "voice" | "typed";
  /** Which brain answered (spirit lines). */
  brain?: string;
  mood?: Mood;
  source?: Source;
  detail?: string;
}

export interface Init {
  type: "init";
  entries: Entry[];
  speak_replies: boolean;
  /** The status line's words for the brain ("Claude · haiku"). */
  brain: string;
  docked: boolean;
  hotkey: string;
}

export type ShownBodyEvent = Extract<BodyEvent, { type: "show" | "heard" | "reply_start" | "reply_delta" | "reply_end" }>;

/** Answer `id` comes from this lane ("Claude · haiku", "Local · …", "Rules · no model"). */
export interface LaneEvent {
  type: "lane";
  id: string;
  brain: string;
}

export type PanelEvent =
  | Init
  | { type: "docked"; docked: boolean }
  | LaneEvent
  | { type: "forgotten" }
  | ShownBodyEvent;

/** Panel to core: Tauri command names (chat::COMMANDS) and their arguments. */
export interface ChatCommands {
  chat_ready: undefined;
  chat_send: { text: string };
  chat_stop: { id: string };
  chat_close: undefined;
  chat_move_start: undefined;
  chat_dock: undefined;
  chat_speak: { on: boolean };
}
export type ChatCommand = keyof ChatCommands;
export const CHAT_COMMANDS: readonly ChatCommand[] = [
  "chat_ready",
  "chat_send",
  "chat_stop",
  "chat_close",
  "chat_move_start",
  "chat_dock",
  "chat_speak",
];

const SHOWN = ["show", "heard", "reply_start", "reply_delta", "reply_end"];

function isEntry(v: unknown): v is Entry {
  if (typeof v !== "object" || v === null) return false;
  const e = v as Record<string, unknown>;
  return typeof e.t === "number" && typeof e.text === "string" && ["owner", "spirit", "update"].includes(e.kind as string);
}

/** Checks the shape of an incoming event; anything else is ignored. */
export function isPanelEvent(v: unknown): v is PanelEvent {
  if (typeof v !== "object" || v === null) return false;
  const e = v as Record<string, unknown>;
  switch (e.type) {
    case "init":
      return (
        Array.isArray(e.entries) &&
        e.entries.every(isEntry) &&
        typeof e.speak_replies === "boolean" &&
        typeof e.brain === "string" &&
        typeof e.docked === "boolean" &&
        typeof e.hotkey === "string"
      );
    case "docked":
      return typeof e.docked === "boolean";
    case "lane":
      return typeof e.id === "string" && typeof e.brain === "string";
    case "forgotten":
      return true;
    default:
      return SHOWN.includes(e.type as string) && isBodyEvent(v) && (e.type !== "show" || isAnnouncement(e.announcement));
  }
}
