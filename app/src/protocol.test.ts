import { describe, expect, it } from "vitest";
import announcementRaw from "../../docs/contracts/announcement.json?raw";
import minimalRaw from "../../docs/contracts/announcement-minimal.json?raw";
import eventsRaw from "../../docs/contracts/body-events.json?raw";
import hitRaw from "../../docs/contracts/hit-regions.json?raw";
import { announcementDetail, BODY_EVENT_TYPES, isAnnouncement, isBodyEvent, validText, type HitRect } from "./protocol";

describe("contract samples (docs/contracts)", () => {
  it("accepts every body event sample, one of each type", () => {
    const events = JSON.parse(eventsRaw) as unknown[];
    expect(events.every(isBodyEvent)).toBe(true);
    const types = new Set(events.map((e) => (e as { type: string }).type));
    expect([...types].sort()).toEqual([...BODY_EVENT_TYPES].sort());
  });

  it("accepts both announcement samples", () => {
    expect(isAnnouncement(JSON.parse(announcementRaw))).toBe(true);
    expect(isAnnouncement(JSON.parse(minimalRaw))).toBe(true);
  });

  it("hit region sample has the HitRect shape", () => {
    const rects = JSON.parse(hitRaw) as HitRect[];
    for (const r of rects) expect(Object.keys(r).sort()).toEqual(["height", "width", "x", "y"]);
  });

  it("refuses malformed events", () => {
    expect(isBodyEvent({ type: "show", announcement: { id: "x" }, hold_ms: 1 })).toBe(false);
    expect(isBodyEvent({ type: "level", rms: "loud" })).toBe(false);
    expect(isBodyEvent({ type: "level", rms: Number.NaN })).toBe(false);
    expect(isBodyEvent({ type: "wave" })).toBe(false);
    expect(isBodyEvent({ type: "side", side: "middle" })).toBe(false);
    expect(isBodyEvent({ type: "side", side: "left" })).toBe(true);
    expect(isBodyEvent({ type: "reply_delta", id: "reply-1" })).toBe(false);
    expect(isBodyEvent({ type: "reply_delta", id: "reply-1", text: "Fifty-one." })).toBe(true);
    expect(isBodyEvent({ type: "reply_end" })).toBe(false);
    expect(isBodyEvent(null)).toBe(false);
  });

  it("reads the optional detail field (contract 2.2)", () => {
    const a = JSON.parse(announcementRaw);
    expect(announcementDetail(a)).toMatch(/^Job finished: 3D test\nFor Item 12/);
    expect(announcementDetail(JSON.parse(minimalRaw))).toBeUndefined();
    expect(announcementDetail({ ...a, detail: "  " })).toBeUndefined();
    expect(announcementDetail({ ...a, detail: "More words." })).toBe("More words.");
  });
});

describe("text rules (ms_protocol::validate_text)", () => {
  it("matches the Rust checks", () => {
    expect(validText("The rite is complete.")).toBe(true);
    expect(validText("  ")).toBe(false);
    expect(validText("é".repeat(300))).toBe(true);
    expect(validText("x".repeat(301))).toBe(false);
    expect(validText("tab\there")).toBe(false);
    expect(validText("bell\u0007")).toBe(false);
    expect(validText("a\u0085b")).toBe(false);
  });
});
