import { describe, expect, it } from "vitest";
import { addressedToOrca, ChatLog, ECHO_MS, MAX_LINES } from "./log";
import { isPanelEvent, type Entry } from "./protocol";

const entries: Entry[] = [
  { t: 1, kind: "owner", text: "what is seventeen times three", origin: "voice" },
  { t: 1, kind: "spirit", text: "Fifty-one.", brain: "claude-haiku-5-5" },
  { t: 2, kind: "update", text: "Build passed.", mood: "done", source: "say" },
  { t: 3, kind: "owner", text: "/orca rerun it", origin: "typed" },
];

describe("ChatLog", () => {
  it("opens with the conversation and updates in order", () => {
    const l = new ChatLog();
    l.init(entries);
    expect(l.lines.map((x) => x.kind)).toEqual(["owner", "spirit", "update", "owner"]);
    expect(l.lines[3].toOrca).toBe(true);
    expect(l.lines[0].toOrca).toBeUndefined();
  });

  it("shows a typed question from the core's echo, then the answer as it streams", () => {
    const l = new ChatLog();
    l.init([]);
    l.sent("what is seventeen times three", 1000);
    l.apply({ type: "heard", text: "what is seventeen times three", final: true }, 1100);
    expect(l.lines).toHaveLength(1);
    expect(l.lines[0]).toMatchObject({ kind: "owner", origin: "typed" });
    expect(l.pending).toBeNull();
    l.apply({ type: "reply_start", id: "reply-1" }, 1200);
    expect(l.streaming).toBe("reply-1");
    expect(l.lines[1]).toMatchObject({ kind: "spirit", text: "", live: true });
    l.apply({ type: "reply_delta", id: "reply-1", text: "Fifty" }, 1300);
    l.apply({ type: "reply_delta", id: "reply-1", text: "Fifty-one." }, 1400);
    expect(l.lines[1].text).toBe("Fifty-one.");
    l.apply({ type: "reply_end", id: "reply-1" }, 1500);
    expect(l.lines[1].live).toBe(false);
    expect(l.streaming).toBeNull();
  });

  it("marks spoken questions, and typed ones only when they are the echo", () => {
    const l = new ChatLog();
    l.apply({ type: "heard", text: "what time is it", final: true }, 0);
    expect(l.lines[0].origin).toBe("voice");
    l.apply({ type: "heard", text: "what ti", final: false }, 0);
    expect(l.lines).toHaveLength(1);
    l.sent("hello", 10_000);
    l.apply({ type: "heard", text: "hello", final: true }, 10_000 + ECHO_MS + 1);
    expect(l.lines[1].origin).toBe("voice");
  });

  it("gives back a typed question the core never echoed", () => {
    const l = new ChatLog();
    l.sent("are you there", 0);
    expect(l.unanswered(ECHO_MS - 1)).toBeNull();
    expect(l.unanswered(ECHO_MS)).toBe("are you there");
    expect(l.unanswered(ECHO_MS + 1)).toBeNull();
    l.sent("again", 0);
    l.apply({ type: "heard", text: "again", final: true }, 10);
    expect(l.unanswered(ECHO_MS)).toBeNull();
  });

  it("picks up an answer already streaming when it opens, and keeps it through init", () => {
    const l = new ChatLog();
    l.apply({ type: "reply_delta", id: "reply-7", text: "Already half" }, 0);
    expect(l.lines[0]).toMatchObject({ kind: "spirit", text: "Already half", live: true });
    l.init(entries);
    expect(l.lines).toHaveLength(entries.length + 1);
    expect(l.lines.at(-1)!.replyId).toBe("reply-7");
  });

  it("drops an answer that ended with no words (the failure comes as an update)", () => {
    const l = new ChatLog();
    l.apply({ type: "reply_start", id: "reply-1" }, 0);
    l.apply({ type: "reply_end", id: "reply-1" }, 10);
    expect(l.lines).toHaveLength(0);
    const a = { id: "a1", source: "system" as const, mood: "failed" as const, text: "My link to Claude is spent until 17:00.", created_ms: 5 };
    expect(l.apply({ type: "show", announcement: a, hold_ms: 10_000 }, 20)).toBe(true);
    expect(l.apply({ type: "show", announcement: a, hold_ms: 10_000 }, 30)).toBe(false);
    expect(l.lines).toHaveLength(1);
    expect(l.lines[0]).toMatchObject({ kind: "update", mood: "failed", source: "system" });
  });

  it("keeps at most MAX_LINES", () => {
    const l = new ChatLog();
    for (let i = 0; i < MAX_LINES + 30; i++) l.apply({ type: "heard", text: `q${i}`, final: true }, i);
    expect(l.lines).toHaveLength(MAX_LINES);
    expect(l.lines[0].text).toBe("q30");
  });
});

describe("lanes and Forget", () => {
  it("labels each answer with the lane that gave it, per reply", () => {
    const l = new ChatLog();
    l.init([]);
    l.apply({ type: "reply_start", id: "reply-1" }, 0);
    expect(l.apply({ type: "lane", id: "reply-1", brain: "Rules · no model" }, 1)).toBe(true);
    l.apply({ type: "reply_delta", id: "reply-1", text: "Timer set for 10 minutes." }, 2);
    l.apply({ type: "reply_end", id: "reply-1" }, 3);
    l.apply({ type: "reply_start", id: "reply-2" }, 4);
    l.apply({ type: "lane", id: "reply-2", brain: "Claude · haiku" }, 5);
    // The router fell to the local model before the first word.
    l.apply({ type: "lane", id: "reply-2", brain: "Local · qwen" }, 6);
    expect(l.apply({ type: "lane", id: "reply-2", brain: "Local · qwen" }, 7)).toBe(false);
    expect(l.lines.map((x) => x.brain)).toEqual(["Rules · no model", "Local · qwen"]);
  });

  it("drops the conversation on Forget and keeps the updates", () => {
    const l = new ChatLog();
    l.init(entries);
    l.apply({ type: "reply_start", id: "reply-9" }, 0);
    l.sent("one more", 0);
    expect(l.apply({ type: "forgotten" }, 1)).toBe(true);
    expect(l.lines.map((x) => x.kind)).toEqual(["update"]);
    expect(l.streaming).toBeNull();
    expect(l.pending).toBeNull();
    // His confirmation comes next, as a new answer.
    l.apply({ type: "reply_start", id: "reply-10" }, 2);
    l.apply({ type: "reply_delta", id: "reply-10", text: "I have forgotten our conversation and my carry note." }, 3);
    expect(l.lines.map((x) => x.kind)).toEqual(["update", "spirit"]);
    expect(l.apply({ type: "forgotten" }, 4)).toBe(true);
    expect(l.apply({ type: "forgotten" }, 5)).toBe(false);
  });
});

describe("addressed to Orca", () => {
  it("follows the core's typed rules", () => {
    expect(addressedToOrca("/orca rerun it")).toBe(true);
    expect(addressedToOrca("  /orca")).toBe(true);
    expect(addressedToOrca("/orcas")).toBe(false);
    expect(addressedToOrca("Tell Orca that the build is done")).toBe(true);
    expect(addressedToOrca("tell orcas about it")).toBe(false);
    expect(addressedToOrca("please tell Orca")).toBe(false);
  });
});

describe("panel events", () => {
  it("accepts the core's events and refuses others", () => {
    expect(isPanelEvent({ type: "init", entries, speak_replies: false, brain: "Claude · haiku", docked: true, hotkey: "" })).toBe(true);
    expect(isPanelEvent({ type: "init", entries: [{ t: 1, kind: "robot", text: "x" }], speak_replies: false, brain: "", docked: true, hotkey: "" })).toBe(false);
    expect(isPanelEvent({ type: "docked", docked: false })).toBe(true);
    expect(isPanelEvent({ type: "reply_delta", id: "reply-1", text: "x" })).toBe(true);
    expect(isPanelEvent({ type: "heard", text: "x", final: true })).toBe(true);
    expect(isPanelEvent({ type: "lane", id: "reply-1", brain: "Claude · haiku" })).toBe(true);
    expect(isPanelEvent({ type: "lane", id: "reply-1" })).toBe(false);
    expect(isPanelEvent({ type: "forgotten" })).toBe(true);
    expect(isPanelEvent({ type: "level", rms: 0.2 })).toBe(false);
    expect(isPanelEvent({ type: "hide" })).toBe(false);
    expect(isPanelEvent(null)).toBe(false);
  });
});
