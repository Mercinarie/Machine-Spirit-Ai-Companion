import { describe, expect, it } from "vitest";
import type { Announcement } from "../protocol";
import { Caption, HISTORY_SHOWN, metaLine } from "./caption";

const time = (ms: number) => `t${ms}`;
const ann = (over: Partial<Announcement> = {}): Announcement => ({
  id: "6f1c2a4e-8b3d-4c7a-9e21-3f5d7b9a1c04",
  source: "watcher",
  mood: "done",
  text: "The 3D test is complete. The Machine Spirit is pleased.",
  created_ms: 5,
  ...over,
});

describe("caption logic", () => {
  it("shows the spoken line with mood, item, dispatch and time", () => {
    const c = new Caption(time);
    c.onShow(ann({ item: 12, dispatch: "ctx_000000000001" }));
    const v = c.view();
    expect(v.mode).toBe("announcement");
    expect(v.text).toBe("The 3D test is complete. The Machine Spirit is pleased.");
    expect(v.meta).toBe("Complete · item 12 · ctx_000000000001 · t5");
    expect(v.detail).toBeNull();
    expect(v.dismiss).toBe("dismiss");
  });

  it("shows a longer detail under the line when the announcement has one", () => {
    const c = new Caption(time);
    c.onShow({ ...ann(), detail: "All eight clips played." } as Announcement);
    expect(c.view().detail).toBe("All eight clips played.");
  });

  it("leaves out absent fields and a zero time", () => {
    expect(metaLine(ann({ mood: "needs-you", created_ms: 0 }), time)).toBe("Needs you");
  });

  it("heard words: partial, then final makes Dismiss cancel the send", () => {
    const c = new Caption(time);
    c.onShow(ann());
    c.onListening(true);
    expect(c.view().listening).toBe(true);
    c.onHeard("Start the bake", false);
    expect(c.view().hint).toBe("Hearing…");
    expect(c.dismissAction()).toBe("dismiss");
    c.onHeard("Start the bake on the eye", true);
    expect(c.pendingSend).toBe(true);
    expect(c.dismissAction()).toBe("cancel_send");
    expect(c.view().hint).toMatch(/Dismiss/);
    c.clearHeard();
    expect(c.dismissAction()).toBe("dismiss");
  });

  it("voice mode with no announcement; Dismiss just closes", () => {
    const c = new Caption(time);
    c.onListening(true);
    const v = c.view();
    expect(v.mode).toBe("voice");
    expect(v.meta).toBe("Voice link");
    expect(v.listening).toBe(true);
    expect(v.hint).toBe("Speak now…");
    expect(c.dismissAction()).toBe("close");
  });

  it("history lists the newest few, newest first, and replaces the line", () => {
    const c = new Caption(time);
    c.onShow(ann());
    const items = Array.from({ length: 8 }, (_, i) => ann({ id: String(i), created_ms: i * 10, text: `n${i}` }));
    c.onHistory(items);
    const v = c.view();
    expect(v.mode).toBe("history");
    expect(v.history).toHaveLength(HISTORY_SHOWN);
    expect(v.history[0].text).toBe("n7");
    expect(v.meta).toBe(`Last ${HISTORY_SHOWN} updates`);
    expect(c.dismissAction()).toBe("close");
    // A new show replaces the history.
    c.onShow(ann({ text: "new" }));
    expect(c.view().mode).toBe("announcement");
  });

  it("clear empties everything", () => {
    const c = new Caption(time);
    c.onShow(ann());
    c.onListening(true);
    c.clear();
    expect(c.view().mode).toBe("empty");
  });
});
